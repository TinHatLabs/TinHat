/*
 * Copyright 2025 LiveKit, Inc.
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *     http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */

#include "livekit/frame_cryptor.h"

#include <map>
#include <memory>

#include "absl/types/optional.h"
#include "api/make_ref_counted.h"
#include "livekit/peer_connection.h"
#include "livekit/peer_connection_factory.h"
#include "livekit/packet_trailer.h"
#include "livekit/webrtc.h"
#include "rtc_base/thread.h"
#include "webrtc-sys/src/frame_cryptor.rs.h"

namespace livekit_ffi {

class ChainedFrameTransformer : public webrtc::FrameTransformerInterface,
                                public webrtc::TransformedFrameCallback {
 public:
  ChainedFrameTransformer(
      webrtc::scoped_refptr<webrtc::FrameTransformerInterface> first,
      webrtc::scoped_refptr<webrtc::FrameTransformerInterface> second)
      : first_(std::move(first)), second_(std::move(second)) {}

  void Transform(
      std::unique_ptr<webrtc::TransformableFrameInterface> frame) override {
    first_->Transform(std::move(frame));
  }

  void RegisterTransformedFrameCallback(
      webrtc::scoped_refptr<webrtc::TransformedFrameCallback> callback) override {
    second_->RegisterTransformedFrameCallback(callback);
    first_->RegisterTransformedFrameCallback(
        webrtc::scoped_refptr<webrtc::TransformedFrameCallback>(this));
  }

  void RegisterTransformedFrameSinkCallback(
      webrtc::scoped_refptr<webrtc::TransformedFrameCallback> callback,
      uint32_t ssrc) override {
    second_->RegisterTransformedFrameSinkCallback(callback, ssrc);
    first_->RegisterTransformedFrameSinkCallback(
        webrtc::scoped_refptr<webrtc::TransformedFrameCallback>(this), ssrc);
  }

  void UnregisterTransformedFrameCallback() override {
    first_->UnregisterTransformedFrameCallback();
    second_->UnregisterTransformedFrameCallback();
  }

  void UnregisterTransformedFrameSinkCallback(uint32_t ssrc) override {
    first_->UnregisterTransformedFrameSinkCallback(ssrc);
    second_->UnregisterTransformedFrameSinkCallback(ssrc);
  }

  void OnTransformedFrame(
      std::unique_ptr<webrtc::TransformableFrameInterface> frame) override {
    second_->Transform(std::move(frame));
  }

 private:
  webrtc::scoped_refptr<webrtc::FrameTransformerInterface> first_;
  webrtc::scoped_refptr<webrtc::FrameTransformerInterface> second_;
};

// PATCH (Tin Hat, desk-leaks): severable sink callbacks for our FrameCryptorTransformers.
//
// libwebrtc's video receive delegate (RtpVideoStreamReceiverFrameTransformerDelegate) and the
// transformer hold strong references to each other: the delegate owns the transformer, the
// transformer keeps the delegate as its per-SSRC sink callback. Only the delegate's Reset()
// breaks that, and RtpVideoStreamReceiver2::SetDepacketizerToDecoderFrameTransformer replaces
// its delegate WITHOUT calling Reset() on the old one (video/rtp_video_stream_receiver2.cc;
// audio's ChannelReceive does reset it). An orphaned delegate and its transformer then keep each
// other alive for the life of the process, and with them the transformer's
// "FrameCryptorTransformer" OS thread: measured, one thread per remote video track, never freed,
// not even when the call ends.
//
// Our transformers wrap every sink callback libwebrtc registers in a SeverableSink and keep a
// handle on it. When the FrameCryptor that owns the transformer is destroyed, it severs them:
// the transformer no longer references any delegate, so an orphaned delegate is freed and the
// transformer (and its thread) goes with the last real reference.
// One per RECEIVER transformer, shared by all of its sink wrappers: once `closed` is set (under
// `mutex`), no wrapper of that transformer forwards again, including a wrapper that a concurrent
// re-registration has already retired, and a delivery in flight has finished. Receive delegates
// (video and audio) only post a task from OnTransformedFrame, so forwarding under the lock never
// blocks on, or calls back into, this code.
struct SinkGate {
  webrtc::Mutex mutex;
  bool closed = false;
};

class SeverableSink : public webrtc::TransformedFrameCallback {
 public:
  // `gate`: the receiver transformer's gate; null for a sender transformer (forwarding stays
  // unsynchronised there: the video sender delegate takes its own lock in OnTransformedFrame).
  SeverableSink(webrtc::scoped_refptr<webrtc::TransformedFrameCallback> inner,
                std::shared_ptr<SinkGate> gate)
      : gate_(std::move(gate)), inner_(std::move(inner)) {}

  void OnTransformedFrame(
      std::unique_ptr<webrtc::TransformableFrameInterface> frame) override {
    if (gate_) {
      webrtc::MutexLock lock(&gate_->mutex);
      if (!gate_->closed && inner_) {
        inner_->OnTransformedFrame(std::move(frame));
      }
      return;
    }
    auto inner = get();
    if (inner) {
      inner->OnTransformedFrame(std::move(frame));
    }
  }

  void StartShortCircuiting() override {
    if (gate_) {
      webrtc::MutexLock lock(&gate_->mutex);
      if (!gate_->closed && inner_) {
        inner_->StartShortCircuiting();
      }
      return;
    }
    auto inner = get();
    if (inner) {
      inner->StartShortCircuiting();
    }
  }

  // Drop the delegate reference. For a receiver wrapper this also waits for a delivery in flight.
  void Sever() {
    webrtc::scoped_refptr<webrtc::TransformedFrameCallback> gone;
    {
      webrtc::MutexLock lock(gate_ ? &gate_->mutex : &mutex_);
      gone = std::move(inner_);
      inner_ = nullptr;
    }
    // `gone` (possibly the last reference to a delegate) is released here, outside the lock
  }

 private:
  webrtc::scoped_refptr<webrtc::TransformedFrameCallback> get() {
    webrtc::MutexLock lock(&mutex_);
    return inner_;
  }
  const std::shared_ptr<SinkGate> gate_;
  webrtc::Mutex mutex_;  // guards inner_ when there is no gate
  webrtc::scoped_refptr<webrtc::TransformedFrameCallback> inner_;
};

class TinHatFrameCryptorTransformer : public webrtc::FrameCryptorTransformer {
 public:
  TinHatFrameCryptorTransformer(webrtc::Thread* signaling_thread,
                                const std::string participant_id,
                                MediaType type,
                                Algorithm algorithm,
                                webrtc::scoped_refptr<webrtc::KeyProvider> key_provider,
                                bool receiver)
      : webrtc::FrameCryptorTransformer(signaling_thread, participant_id, type,
                                        algorithm, key_provider),
        gate_(receiver ? std::make_shared<SinkGate>() : nullptr) {}

  // Drop every sink reference this transformer holds (see SeverableSink). Receivers: when this
  // returns, nothing is forwarded any more and no delivery is in flight. Idempotent; a sink
  // registered afterwards never holds its delegate.
  void SeverSinks() {
    webrtc::scoped_refptr<SeverableSink> single;
    std::map<uint32_t, webrtc::scoped_refptr<SeverableSink>> per_ssrc;
    {
      webrtc::MutexLock lock(&sinks_mutex_);
      severed_ = true;
      single = std::move(single_);
      single_ = nullptr;
      per_ssrc.swap(per_ssrc_);
    }
    if (gate_) {
      webrtc::MutexLock lock(&gate_->mutex);
      gate_->closed = true;
    }
    if (single) {
      single->Sever();
    }
    for (auto& [ssrc, sink] : per_ssrc) {
      sink->Sever();
    }
  }

 protected:
  void RegisterTransformedFrameCallback(
      webrtc::scoped_refptr<webrtc::TransformedFrameCallback> callback) override {
    webrtc::scoped_refptr<SeverableSink> sink;
    webrtc::scoped_refptr<SeverableSink> old;
    {
      webrtc::MutexLock lock(&sinks_mutex_);
      // after SeverSinks(): registered, but empty from the start (never holds the delegate)
      sink = webrtc::make_ref_counted<SeverableSink>(
          severed_ ? nullptr : std::move(callback), gate_);
      if (!severed_) {
        old = std::move(single_);
        single_ = sink;
      }
    }
    webrtc::FrameCryptorTransformer::RegisterTransformedFrameCallback(sink);
    if (old) {
      old->Sever();
    }
  }

  void UnregisterTransformedFrameCallback() override {
    webrtc::FrameCryptorTransformer::UnregisterTransformedFrameCallback();
    webrtc::scoped_refptr<SeverableSink> old;
    {
      webrtc::MutexLock lock(&sinks_mutex_);
      old = std::move(single_);
      single_ = nullptr;
    }
    if (old) {
      old->Sever();
    }
  }

  void RegisterTransformedFrameSinkCallback(
      webrtc::scoped_refptr<webrtc::TransformedFrameCallback> callback,
      uint32_t ssrc) override {
    webrtc::scoped_refptr<SeverableSink> sink;
    webrtc::scoped_refptr<SeverableSink> old;
    {
      webrtc::MutexLock lock(&sinks_mutex_);
      sink = webrtc::make_ref_counted<SeverableSink>(
          severed_ ? nullptr : std::move(callback), gate_);
      if (!severed_) {
        auto& slot = per_ssrc_[ssrc];
        old = std::move(slot);
        slot = sink;
      }
    }
    webrtc::FrameCryptorTransformer::RegisterTransformedFrameSinkCallback(sink, ssrc);
    if (old) {
      old->Sever();
    }
  }

  void UnregisterTransformedFrameSinkCallback(uint32_t ssrc) override {
    webrtc::FrameCryptorTransformer::UnregisterTransformedFrameSinkCallback(ssrc);
    webrtc::scoped_refptr<SeverableSink> old;
    {
      webrtc::MutexLock lock(&sinks_mutex_);
      auto it = per_ssrc_.find(ssrc);
      if (it != per_ssrc_.end()) {
        old = std::move(it->second);
        per_ssrc_.erase(it);
      }
    }
    if (old) {
      old->Sever();
    }
  }

 private:
  const std::shared_ptr<SinkGate> gate_;  // receivers only
  webrtc::Mutex sinks_mutex_;
  bool severed_ = false;
  webrtc::scoped_refptr<SeverableSink> single_;
  std::map<uint32_t, webrtc::scoped_refptr<SeverableSink>> per_ssrc_;
};

// PATCH (Tin Hat, desk-leaks): what a receiver gets when its cryptor goes away. A null
// transformer can't be set on this libwebrtc's video receiver (see ~FrameCryptor), and the
// receiver (VideoRtpReceiver::frame_transformer_ and its stream's delegate) otherwise keeps the
// cryptor's transformer — and its OS thread — for as long as the receiver lives: in unified plan
// that is until the PeerConnection closes, so every remote video track a long call ever had
// kept a thread. This one has no thread and holds nothing; frames that still reach it (a track
// whose cryptor is gone has ended) are dropped, never passed on undecrypted.
class DroppingFrameTransformer : public webrtc::FrameTransformerInterface {
 public:
  void Transform(std::unique_ptr<webrtc::TransformableFrameInterface>) override {}
  void RegisterTransformedFrameCallback(
      webrtc::scoped_refptr<webrtc::TransformedFrameCallback>) override {}
  void RegisterTransformedFrameSinkCallback(
      webrtc::scoped_refptr<webrtc::TransformedFrameCallback>, uint32_t) override {}
  void UnregisterTransformedFrameCallback() override {}
  void UnregisterTransformedFrameSinkCallback(uint32_t) override {}
};

// Which transformer each receiver has from us right now (receivers only). A cryptor whose
// receiver has since been given a newer transformer (a receiver reused for another track) must not
// touch it. The check, the native setter and the record are made under ONE lock, for every attach
// and detach: an old cryptor's detach can never land after a new cryptor's attach. The setter is a
// blocking call to libwebrtc's worker thread (RtpReceiver proxy: SetFrameTransformer is a
// secondary-thread method); the worker never makes or drops a FrameCryptor, so it never waits for
// this lock. While a cryptor's receiver holds a reference, the receiver's address can't be reused.
//
// Replacing another cryptor's transformer (a receiver reused, or rebuilt for another identity): that
// transformer is severed FIRST, under the same lock. In this libwebrtc the receiver replaces its
// delegate without resetting it, so a delivery of the old transformer could otherwise still post
// work for the old delegate after the switch, and run after the receive stream is gone. The entry's
// raw pointers are valid while the entry exists: the receiver keeps the attached transformer (and, in
// a chain, the e2ee transformer inside it) until this lock replaces it, and an entry is erased by the
// cryptor that owns it (detach_rx_if_ours) or replaced here, so it never outlives its receiver.
struct RxAttached {
  const webrtc::FrameTransformerInterface* attached;
  TinHatFrameCryptorTransformer* e2ee;
};
static webrtc::Mutex g_rx_attached_mutex;
static std::map<const void*, RxAttached> g_rx_attached;

//
// `update_only` (a later change by the SAME cryptor, e.g. the packet-trailer chain): only when this
// cryptor is still the receiver's current one. A stale cryptor whose receiver now serves a newer
// track changes nothing and severs nobody.
static void attach_rx(const webrtc::scoped_refptr<webrtc::RtpReceiverInterface>& rx,
                      const webrtc::scoped_refptr<webrtc::FrameTransformerInterface>& t,
                      TinHatFrameCryptorTransformer* e2ee,
                      bool update_only = false) {
  webrtc::MutexLock lock(&g_rx_attached_mutex);
  auto it = g_rx_attached.find(rx.get());
  if (update_only && (it == g_rx_attached.end() || it->second.e2ee != e2ee)) {
    return;
  }
  if (it != g_rx_attached.end() && it->second.e2ee != e2ee) {
    it->second.e2ee->SeverSinks();
  }
  rx->SetDepacketizerToDecoderFrameTransformer(t);
  g_rx_attached[rx.get()] = RxAttached{t.get(), e2ee};
}

// When `t` is still what we attached to `rx`: give `rx` a DroppingFrameTransformer and forget it.
static void detach_rx_if_ours(const webrtc::scoped_refptr<webrtc::RtpReceiverInterface>& rx,
                              const webrtc::FrameTransformerInterface* t) {
  webrtc::MutexLock lock(&g_rx_attached_mutex);
  auto it = g_rx_attached.find(rx.get());
  if (it == g_rx_attached.end() || it->second.attached != t) {
    return;
  }
  rx->SetDepacketizerToDecoderFrameTransformer(
      webrtc::make_ref_counted<DroppingFrameTransformer>());
  g_rx_attached.erase(it);
}

webrtc::FrameCryptorTransformer::Algorithm AlgorithmToFrameCryptorAlgorithm(
    Algorithm algorithm) {
  switch (algorithm) {
    case Algorithm::AesGcm:
      return webrtc::FrameCryptorTransformer::Algorithm::kAesGcm;
    case Algorithm::AesCbc:
      return webrtc::FrameCryptorTransformer::Algorithm::kAesCbc;
    default:
      return webrtc::FrameCryptorTransformer::Algorithm::kAesGcm;
  }
}

webrtc::KeyDerivationAlgorithm
KeyDerivationAlgorithmToFrameCryptorKeyDerivationAlgorithm(
    KeyDerivationAlgorithm algorithm) {
  switch (algorithm) {
    case KeyDerivationAlgorithm::PBKDF2:
      return webrtc::KeyDerivationAlgorithm::kPBKDF2;
    case KeyDerivationAlgorithm::HKDF:
      return webrtc::KeyDerivationAlgorithm::kHKDF;
    default:
      return webrtc::KeyDerivationAlgorithm::kPBKDF2;
  }
}

KeyProvider::KeyProvider(KeyProviderOptions options) {
  webrtc::KeyProviderOptions rtc_options;
  rtc_options.shared_key = options.shared_key;

  std::vector<uint8_t> ratchet_salt;
  std::copy(options.ratchet_salt.begin(), options.ratchet_salt.end(),
            std::back_inserter(ratchet_salt));

  rtc_options.ratchet_salt = ratchet_salt;
  rtc_options.ratchet_window_size = options.ratchet_window_size;
  rtc_options.failure_tolerance = options.failure_tolerance;
  rtc_options.key_ring_size = options.key_ring_size;
  rtc_options.key_derivation_algorithm =
      KeyDerivationAlgorithmToFrameCryptorKeyDerivationAlgorithm(
          options.key_derivation_algorithm);
  // PATCH (Tin Hat): drop, never pass through, frames that meet a disabled cryptor.
  rtc_options.discard_frame_when_cryptor_not_ready =
      options.discard_frame_when_cryptor_not_ready;
  impl_ =
      new webrtc::RefCountedObject<webrtc::DefaultKeyProviderImpl>(rtc_options);
  // PATCH (Tin Hat): libwebrtc's KeyProviderOptions copy constructor omits
  // discard_frame_when_cryptor_not_ready, and DefaultKeyProviderImpl copies the
  // options by value, so the provider's own member was left UNINITIALIZED (on every
  // build). Write it into the provider's options_ (options() returns that member by
  // reference); read back by discard_frame_when_cryptor_not_ready() below.
  impl_->options().discard_frame_when_cryptor_not_ready =
      options.discard_frame_when_cryptor_not_ready;
}

FrameCryptor::FrameCryptor(
    std::shared_ptr<RtcRuntime> rtc_runtime,
    const std::string participant_id,
    webrtc::FrameCryptorTransformer::Algorithm algorithm,
    webrtc::scoped_refptr<webrtc::KeyProvider> key_provider,
    webrtc::scoped_refptr<webrtc::RtpSenderInterface> sender)
    : rtc_runtime_(rtc_runtime),
      participant_id_(participant_id),
      key_provider_(key_provider),
      sender_(sender) {
  auto mediaType =
      sender->track()->kind() == "audio"
          ? webrtc::FrameCryptorTransformer::MediaType::kAudioFrame
          : webrtc::FrameCryptorTransformer::MediaType::kVideoFrame;
  e2ee_transformer_ = webrtc::scoped_refptr<webrtc::FrameCryptorTransformer>(
      new TinHatFrameCryptorTransformer(rtc_runtime->signaling_thread(),
                                        participant_id, mediaType, algorithm,
                                        key_provider_, /*receiver=*/false));
  sender->SetEncoderToPacketizerFrameTransformer(e2ee_transformer_);
  e2ee_transformer_->SetEnabled(false);
}

FrameCryptor::FrameCryptor(
    std::shared_ptr<RtcRuntime> rtc_runtime,
    const std::string participant_id,
    webrtc::FrameCryptorTransformer::Algorithm algorithm,
    webrtc::scoped_refptr<webrtc::KeyProvider> key_provider,
    webrtc::scoped_refptr<webrtc::RtpReceiverInterface> receiver)
    : rtc_runtime_(rtc_runtime),
      participant_id_(participant_id),
      key_provider_(key_provider),
      receiver_(receiver) {
  auto mediaType =
      receiver->track()->kind() == "audio"
          ? webrtc::FrameCryptorTransformer::MediaType::kAudioFrame
          : webrtc::FrameCryptorTransformer::MediaType::kVideoFrame;
  e2ee_transformer_ = webrtc::scoped_refptr<webrtc::FrameCryptorTransformer>(
      new TinHatFrameCryptorTransformer(rtc_runtime->signaling_thread(),
                                        participant_id, mediaType, algorithm,
                                        key_provider_, /*receiver=*/true));
  attach_rx(receiver, e2ee_transformer_,
            static_cast<TinHatFrameCryptorTransformer*>(e2ee_transformer_.get()));
  e2ee_transformer_->SetEnabled(false);
}

FrameCryptor::~FrameCryptor() {
  if (observer_) {
    unregister_observer();
  }
  // PATCH (Tin Hat): detach the transformer from the RTP sender/receiver.
  //
  // The constructor attaches it (SetEncoderToPacketizerFrameTransformer /
  // SetDepacketizerToDecoderFrameTransformer) and nothing ever detached it, so the
  // sender/receiver kept a reference to the FrameCryptorTransformer — and its
  // "FrameCryptorTra" OS thread — alive after this wrapper was destroyed. Result: one
  // leaked thread PER CALL, monotonically (measured on the dev laptop: a 12-cycle
  // join/leave soak leaked 12; with this detach it stays at 0).
  //
  // Detaching drops the LAST reference (this object's own e2ee_transformer_ scoped_refptr
  // is released right after), which is what actually joins the thread — doing it from
  // set_enabled(false) instead does NOT free it, because this object still holds a ref.
  //
  // Safety: these calls proxy onto libwebrtc's signaling thread, so they are only valid
  // while it is alive. That holds for every real teardown (leave call / room close / app
  // exit via the signal path, which _exit()s). The one place it is NOT true is a C++
  // static-destructor teardown after the threads are gone — so the headless gates in
  // main.rs exit with libc::_exit() rather than std::process::exit().
  if (sender_) {
    sender_->SetEncoderToPacketizerFrameTransformer(nullptr);
  }
  // NOTE: the RECEIVER cannot be detached with nullptr. This libwebrtc build's
  // RtpVideoStreamReceiver2::SetDepacketizerToDecoderFrameTransformer(nullptr) does not
  // null-check — it builds a delegate and calls Init() on the null transformer, which
  // SEGVs on the worker thread (backtrace captured under gdb via the headless gates:
  // RtpVideoStreamReceiverFrameTransformerDelegate::Init).
  //
  // PATCH (Tin Hat, desk-leaks): remote-track cryptors kept their thread for the rest of the
  // process (measured: one per remote video track, still there after the call ended; 34 in a
  // 9-hour session). Two references kept the transformer alive, and both must go (lab: either
  // half alone still leaked one thread per remote video track):
  //  1. the video receive delegate <-> transformer cycle (see SeverableSink): this transformer's
  //     sink callbacks are severed FIRST. For a receiver, SeverSinks() closes the transformer's
  //     gate and waits for a delivery in flight, so afterwards nothing can post work for the old
  //     delegate; the receiver's
  //     SetDepacketizerToDecoderFrameTransformer below (which, in this libwebrtc, replaces the
  //     delegate without resetting it) runs on the worker thread after any work already posted
  //     there, while the receive stream still exists. No task can then reach a stream that is gone.
  //  2. the receiver keeps the transformer it was given last (VideoRtpReceiver /
  //     AudioRtpReceiver::frame_transformer_, re-applied to every new media channel). When that is
  //     still ours, it gets a thread-less DroppingFrameTransformer instead (a receiver reused for
  //     a newer track already has that track's transformer and is left alone; see attach_rx).
  // Same thread rules as the sender detach above. Both our constructors make a
  // TinHatFrameCryptorTransformer. Keys are not touched: they live in the key provider.
  // Known limit: a receiver with a packet-trailer chain (set_packet_trailer_handler) keeps a
  // chain <-> trailer-transformer cycle of its own; the Rust manager never chains a receiver in
  // an encrypted room, so the app does not reach it.
  static_cast<TinHatFrameCryptorTransformer*>(e2ee_transformer_.get())->SeverSinks();
  if (receiver_) {
    const webrtc::FrameTransformerInterface* ours =
        chained_transformer_
            ? chained_transformer_.get()
            : static_cast<webrtc::FrameTransformerInterface*>(e2ee_transformer_.get());
    detach_rx_if_ours(receiver_, ours);
  }
}

void FrameCryptor::register_observer(
    rust::Box<RtcFrameCryptorObserverWrapper> observer) const {
  webrtc::MutexLock lock(&mutex_);
  observer_ = webrtc::make_ref_counted<NativeFrameCryptorObserver>(
      std::move(observer), this);
  e2ee_transformer_->RegisterFrameCryptorTransformerObserver(observer_);
}

void FrameCryptor::unregister_observer() const {
  webrtc::MutexLock lock(&mutex_);
  observer_ = nullptr;
  e2ee_transformer_->UnRegisterFrameCryptorTransformerObserver();
}

void FrameCryptor::set_packet_trailer_handler(
    std::shared_ptr<PacketTrailerHandler> handler) const {
  if (!handler) {
    return;
  }

  auto timestamp_transformer = handler->transformer();
  if (!timestamp_transformer) {
    return;
  }

  webrtc::scoped_refptr<webrtc::FrameTransformerInterface> first;
  webrtc::scoped_refptr<webrtc::FrameTransformerInterface> second;
  if (sender_) {
    first = e2ee_transformer_;
    second = timestamp_transformer;
  } else if (receiver_) {
    first = timestamp_transformer;
    second = e2ee_transformer_;
  } else {
    return;
  }

  chained_transformer_ =
      webrtc::make_ref_counted<ChainedFrameTransformer>(first, second);

  if (sender_) {
    sender_->SetEncoderToPacketizerFrameTransformer(chained_transformer_);
  }
  if (receiver_) {
    attach_rx(receiver_, chained_transformer_,
              static_cast<TinHatFrameCryptorTransformer*>(e2ee_transformer_.get()),
              /*update_only=*/true);
  }
}

NativeFrameCryptorObserver::NativeFrameCryptorObserver(
    rust::Box<RtcFrameCryptorObserverWrapper> observer,
    const FrameCryptor* fc)
    : observer_(std::move(observer)), fc_(fc) {}

NativeFrameCryptorObserver::~NativeFrameCryptorObserver() {}

void NativeFrameCryptorObserver::OnFrameCryptionStateChanged(
    const std::string participant_id,
    webrtc::FrameCryptionState state) {
  observer_->on_frame_cryption_state_change(
      participant_id, static_cast<FrameCryptionState>(state));
}

void FrameCryptor::set_enabled(bool enabled) const {
  webrtc::MutexLock lock(&mutex_);
  e2ee_transformer_->SetEnabled(enabled);
}

bool FrameCryptor::enabled() const {
  webrtc::MutexLock lock(&mutex_);
  return e2ee_transformer_->enabled();
}

void FrameCryptor::set_key_index(int32_t index) const {
  webrtc::MutexLock lock(&mutex_);
  e2ee_transformer_->SetKeyIndex(index);
}

int32_t FrameCryptor::key_index() const {
  webrtc::MutexLock lock(&mutex_);
  return e2ee_transformer_->key_index();
}

DataPacketCryptor::DataPacketCryptor(
    webrtc::FrameCryptorTransformer::Algorithm algorithm,
    webrtc::scoped_refptr<webrtc::KeyProvider> key_provider)
    : data_packet_cryptor_(
          webrtc::make_ref_counted<webrtc::DataPacketCryptor>(algorithm,
                                                              key_provider)) {}

EncryptedPacket DataPacketCryptor::encrypt_data_packet(
    const ::rust::String participant_id,
    uint32_t key_index,
    rust::Vec<::std::uint8_t> data) const {
  std::vector<uint8_t> data_vec;
  std::copy(data.begin(), data.end(), std::back_inserter(data_vec));

  auto result = data_packet_cryptor_->Encrypt(
      std::string(participant_id.data(), participant_id.size()), key_index,
      data_vec);

  if (!result.ok()) {
    throw std::runtime_error(std::string("Failed to encrypt data packet: ") +
                             result.error().message());
  }

  auto& packet = result.value();

  EncryptedPacket encrypted_packet;
  encrypted_packet.data = rust::Vec<uint8_t>();
  std::copy(packet->data.begin(), packet->data.end(),
            std::back_inserter(encrypted_packet.data));

  encrypted_packet.iv = rust::Vec<uint8_t>();
  std::copy(packet->iv.begin(), packet->iv.end(),
            std::back_inserter(encrypted_packet.iv));

  encrypted_packet.key_index = packet->key_index;

  return encrypted_packet;
}

rust::Vec<::std::uint8_t> DataPacketCryptor::decrypt_data_packet(
    const ::rust::String participant_id,
    const EncryptedPacket& encrypted_packet) const {
  std::vector<uint8_t> data_vec;
  std::copy(encrypted_packet.data.begin(), encrypted_packet.data.end(),
            std::back_inserter(data_vec));

  std::vector<uint8_t> iv_vec;
  std::copy(encrypted_packet.iv.begin(), encrypted_packet.iv.end(),
            std::back_inserter(iv_vec));

  auto native_encrypted_packet =
      webrtc::make_ref_counted<webrtc::EncryptedPacket>(
          std::move(data_vec), std::move(iv_vec), encrypted_packet.key_index);

  auto result = data_packet_cryptor_->Decrypt(
      std::string(participant_id.data(), participant_id.size()),
      native_encrypted_packet);

  if (!result.ok()) {
    throw std::runtime_error(std::string("Failed to decrypt data packet: ") +
                             result.error().message());
  }

  rust::Vec<uint8_t> decrypted_data;
  auto& decrypted = result.value();
  std::copy(decrypted.begin(), decrypted.end(),
            std::back_inserter(decrypted_data));
  return decrypted_data;
}

std::shared_ptr<KeyProvider> new_key_provider(KeyProviderOptions options) {
  return std::make_shared<KeyProvider>(options);
}

std::shared_ptr<FrameCryptor> new_frame_cryptor_for_rtp_sender(
    std::shared_ptr<PeerConnectionFactory> peer_factory,
    const ::rust::String participant_id,
    Algorithm algorithm,
    std::shared_ptr<KeyProvider> key_provider,
    std::shared_ptr<RtpSender> sender) {
  return std::make_shared<FrameCryptor>(
      peer_factory->rtc_runtime(),
      std::string(participant_id.data(), participant_id.size()),
      AlgorithmToFrameCryptorAlgorithm(algorithm),
      key_provider->rtc_key_provider(), sender->rtc_sender());
}

std::shared_ptr<FrameCryptor> new_frame_cryptor_for_rtp_receiver(
    std::shared_ptr<PeerConnectionFactory> peer_factory,
    const ::rust::String participant_id,
    Algorithm algorithm,
    std::shared_ptr<KeyProvider> key_provider,
    std::shared_ptr<RtpReceiver> receiver) {
  return std::make_shared<FrameCryptor>(
      peer_factory->rtc_runtime(),
      std::string(participant_id.data(), participant_id.size()),
      AlgorithmToFrameCryptorAlgorithm(algorithm),
      key_provider->rtc_key_provider(), receiver->rtc_receiver());
}

std::shared_ptr<DataPacketCryptor> new_data_packet_cryptor(
    Algorithm algorithm,
    std::shared_ptr<KeyProvider> key_provider) {
  return std::make_shared<DataPacketCryptor>(
      AlgorithmToFrameCryptorAlgorithm(algorithm),
      key_provider->rtc_key_provider());
}

}  // namespace livekit_ffi
