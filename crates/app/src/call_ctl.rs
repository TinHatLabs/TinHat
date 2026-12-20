//! CallController — full call participation from QML over ONE LiveKit Room
//! (`CallSession`): join/leave, mic mute, screen-share. Mirrors the proven
//! screen-share orchestration (`stream::do_start_share`) but joins as a real
//! participant (mic + remote audio) and folds the screen-share into the same Room.

use core::pin::Pin;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use cxx_qt::Threading;
use cxx_qt_lib::QString;
use tinhat_streamer::call::CallEvent;
use tinhat_streamer::CallSession;
use matrix_sdk::ruma::events::AnyToDeviceEvent;
use matrix_sdk::ruma::serde::Raw;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::Mutex;

#[cxx_qt::bridge]
pub mod qobject {
    extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name] // snake_case Rust -> camelCase QML (joinCall, leaveCall, micMuted…)
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(bool, in_call)] //    QML: inCall
        #[qproperty(bool, connecting)] // QML: connecting
        #[qproperty(bool, sharing)] //    QML: sharing — screen-share live
        #[qproperty(bool, push_to_talk)] //  QML: pushToTalk — hold-to-speak instead of toggle-mute
        #[qproperty(bool, ptt_speaking)] //  QML: pttSpeaking — the key is down right now (UI cue)
        #[qproperty(bool, mic_muted)] //  QML: micMuted
        #[qproperty(QString, status)] //  QML: status
        #[qproperty(QString, room_id)] // QML: roomId
        #[qproperty(QString, outputs)] // QML: outputs — JSON [{node,label}] sinks
        #[qproperty(QString, output_name)] // QML: outputName — selected sink node
        #[qproperty(QString, inputs)] // QML: inputs — JSON [{node,label}] mics
        #[qproperty(QString, input_name)] // QML: inputName — selected mic node
        #[qproperty(QString, video_tiles)] // QML: videoTiles — JSON [{id,participant}]
        #[qproperty(bool, rec_active)] // QML: recActive — the Memories recorder is capturing this call (0.8.8: indicator, NOT a tile)
        #[qproperty(QString, conn_test)] // QML: connTest — throughput probe status/result
        #[qproperty(bool, camera_on)] //   QML: cameraOn — local camera live
        #[qproperty(QString, cameras)] //  QML: cameras — JSON [{node,label}] cams
        #[qproperty(QString, camera_name)] // QML: cameraName — selected camera device.path
        #[qproperty(QString, share_quality)] // QML: shareQuality — "maxW maxH fps kbps"
        #[qproperty(QString, share_effort)] // QML: shareEffort — GPU share encoder effort: "quality" | "light" (12.2.2)
        #[qproperty(QString, share_hw_encoder)] // QML: shareHwEncoder — this PC's hardware share encoder (12.2.3): "nvenc-av1" | "nvenc-h264" | "vaapi-h264" | "none"; "" = not probed yet (probeShareHwEncoder)
        #[qproperty(QString, cam_encoder)] // QML: camEncoder — camera encoder choice "auto" | "gpu" | "cpu" (12.2.2)
        #[qproperty(QString, cam_quality)] // QML: camQuality — "W H FPS KBPS SIM01"
        #[qproperty(QString, recv_quality)] // QML: recvQuality — auto|high|medium|low
        #[qproperty(bool, music_playing)] // QML: musicPlaying — #7 music 2nd-track live
        #[qproperty(bool, music_owned)] // QML: musicOwned — 12.3.1: the shared sound goes with the screen share (share_sound)
        #[qproperty(i32, sound_notice_rev)] // QML: soundNoticeRev — 12.3.1: bumps when a screen share ended and the person's own sound keeps going
        #[qproperty(bool, mic_denoise)] // QML: micDenoise — #7 RNNoise mic noise-cancel (default OFF)
        #[qproperty(bool, mic_aec)] //     QML: micAec — acoustic echo cancellation (default ON)
        #[qproperty(bool, mic_agc)] // QML: micAgc — libwebrtc auto-gain-control (SEPARATE; default OFF)
        #[qproperty(QString, mic_ns_mode)] // QML: micNsMode — "off" | "standard" (WebRTC NS in webrtcdsp) | "strong" (RNNoise) (0.8.25)
        #[qproperty(u32, selfview_gen)] // QML: selfviewGen — 0.8.28: bumps whenever the self-view pipeline is rebuilt (device switch / stall restart); the grid re-creates that one tile so it re-attaches
        // Health of the two cancellers, so the UI can grey a control out and say why
        // instead of offering a switch that silently does nothing.
        #[qproperty(bool, nc_available)] //  QML: ncAvailable — the RNNoise element is installed at all
        #[qproperty(bool, ec_degraded)] //   QML: ecDegraded — EC is wanted but is NOT running right now
        #[qproperty(QString, ec_note)] //    QML: ecNote — 0.8.31: what echo cancellation is doing, measured ("" = nothing to say)
        #[qproperty(QString, ec_outputs)] // QML: ecOutputs — 0.8.33: JSON [node…] the speaker outputs summed into the echo reference (""/[] = Tin Hat's own output)
        #[qproperty(QString, aec_engine)] // QML: aecEngine — "webrtc-dsp" (in-app) | "pipewire-module" (legacy Linux) (0.8.25)
        #[qproperty(bool, mic_silent)] //    QML: micSilent — the live mic has delivered only digital silence for 10 s (0.8.25)
        #[qproperty(bool, output_missing)] // QML: outputMissing — no usable output device at join (PipeWire dummy output) (0.8.25)
        #[qproperty(QString, audio_sources)] // QML: audioSources — JSON [{node,label}] shareable sources
        #[qproperty(QString, music_source_name)] // QML: musicSourceName — saved share-source node
        #[qproperty(QString, audio_apps)] // QML: audioApps — JSON [{id,label,detail,active}] per-app share sources (0.8.22)
        #[qproperty(bool, share_rec_only)] // QML: shareRecOnly — our share is / will be "for the recording only"
        #[qproperty(QString, rec_only_flags)] // QML: recOnlyFlags — JSON {tileId:[recOnly,tunedIn]}
        #[qproperty(bool, game_chat)] // QML: gameChat — I am in the game's own voice chat (0.8.23)
        #[qproperty(QString, game_chat_peers)] // QML: gameChatPeers — JSON {me,peers[],muted[]}
        #[qproperty(QString, corner_json)] //     QML: cornerJson — 9.4 corners {mine,active,members[],corners{}}
        #[qproperty(QString, audio_levels)] // QML: audioLevels — #B JSON [{user,category,rms}] live levels
        #[qproperty(QString, mic_level)] // QML: micLevel — #B local mic RMS "0.0".."1.0" as a string
        #[qproperty(QString, mic_level_pre)] // QML: micLevelPre — PRE-denoise mic RMS (noise-cancel before/after meter)
        #[qproperty(QString, output_level)] // QML: outputLevel — speaker/sink RMS "0.0".."1.0" as a string
        #[qproperty(QString, speakers)] // QML: speakers — {"me":identity,"active":[identities]} SFU active-speaker list
        #[qproperty(QString, publish_stats)] // QML: publishStats — outgoing stream health JSON [{kind,enc,w,h,fps,sendKbps,qlim,lossPct,...}]
        #[qproperty(bool, hanging_up)] // QML: hangingUp — leave teardown in progress; block rejoin until done
        #[qproperty(bool, deafened)] // QML: deafened — all incoming call audio muted (output deafen)
        #[qproperty(bool, watching)] // QML: watching — Pad QOL: joined to WATCH (no mic captured until Talk here)
        #[qproperty(bool, no_capture)] // QML: noCapture — watching and the mic not chosen yet (the streamer refuses capture)
        #[qproperty(bool, reconnecting)] // QML: reconnecting — SFU connection dropped, auto-reconnecting
        #[qproperty(bool, call_failed)] // QML: callFailed — call ended unexpectedly (terminal disconnect)
        #[qproperty(QString, fail_reason)] // QML: failReason — 10.1: plain-English reason a JOIN failed ("" for a mid-call drop)
        #[qproperty(bool, mic_monitoring)] // QML: micMonitoring — standalone mic meter running (settings noise pane)
        #[qproperty(bool, output_monitoring)] // QML: outputMonitoring — standalone speaker meter running (settings Audio pane)
        // RBAC (docs/RBAC.md §5.4): server-enforced call moderation.
        #[qproperty(QString, call_perms_json)] // QML: callPermsJson — {"<key>":bool,…} my effective permissions in the call room ("{}" outside a call)
        #[qproperty(bool, can_moderate_call)] // QML: canModerateCall — callPerms.moderate_calls
        #[qproperty(bool, server_muted)] // QML: serverMuted — a moderator muted MY mic for everyone (mic button locked)
        #[qproperty(QString, server_muted_by)] // QML: serverMutedBy — that moderator's display name ("a moderator" when unknown; "" when not muted)
        #[qproperty(QString, removed_by)] // QML: removedBy — display name of the moderator who disconnected me from the last call ("" otherwise; cleared on the next join)
        #[qproperty(i32, moderation_rev)] // QML: moderationRev — bumps whenever the server-muted map changes (tiles carry serverMuted / serverMutedBy)
        #[qproperty(QString, last_error)] // QML: lastError — last failed moderation action, user-facing (the server's own message)
        #[qproperty(i32, error_rev)] // QML: errorRev — bumps on EVERY lastError set (same text twice still toasts)
        // 12.1.17 (D04.6): ask to be unmuted + Undo (unmuteask.rs; web unmuteask.ts)
        #[qproperty(QString, unmute_asks_json)] // QML: unmuteAsksJson — ["<identity>",…] people whose hand is up for ME (I may unmute them); "" = none
        #[qproperty(i32, unmute_toast_rev)] // QML: unmuteToastRev — bumps when toasts whose button unmutes someone are queued (takeUnmuteToasts)
        #[qproperty(QString, hear_json)] // QML: hearJson — 10.5 "can they hear me?" state (streamer hear.rs; "{}" outside a call)
        #[qproperty(QString, same_room_json)] // QML: sameRoomJson — 11.3 same room {linked,holder,live,ask,pending,spk,groups,rawOk} ("{}" outside a call)
        #[qproperty(bool, same_room_auto)] // QML: sameRoomAuto — 11.3: link up automatically with remembered people (default on, persisted)
        #[qproperty(QString, call_host_prompt)] // QML: callHostPrompt — calls round M1: the "hosted elsewhere" sheet JSON {room,host,serviceUrl,advertiser,advertiserName,words} ("" = none)
        #[qproperty(QString, call_hosts_json)] // QML: callHostsJson — Settings › Calls › "Call hosts you trust": JSON ["host[:port]", …]
        type CallController = super::CallControllerRust;

        #[qinvokable]
        fn join_call(self: Pin<&mut CallController>, room_id: &QString);
        /// QML: callctl.joinCallPressed(roomId) — a Join PRESS (header, call island, palette, Pad bar, auto-join at
        /// sign-in): always a normal join — a new episode in the watch ledger (watch_session.rs, 12.1.7). Internal
        /// rejoins (a drop's recovery, a queued join, the call-host sheet's go-ahead) ask the ledger, which joins only
        /// the episode they belong to, in its own mode. join_call is the same as a press.
        #[qinvokable]
        fn join_call_pressed(self: Pin<&mut CallController>, room_id: &QString);
        #[qinvokable]
        fn leave_call(self: Pin<&mut CallController>);
        /// QML: callctl.watchCall(roomId) — Pad QOL: join to WATCH (a normal, visible join; no microphone captured,
        /// deafened before connect, camera off). Every rejoin of that room stays a watch join until a leave / Talk here.
        #[qinvokable]
        fn watch_call(self: Pin<&mut CallController>, room_id: &QString);
        /// QML: callctl.watchTalk(on) — watching: talk from this device (captures + publishes the mic, hearing on too)
        /// or stop talking (mutes it). Only ever this device's own press.
        #[qinvokable]
        fn watch_talk(self: Pin<&mut CallController>, on: bool);
        /// QML: callctl.padWatchOffered() — Watch is on in this build AND this server mints subscribe-only Watch tokens
        /// (WATCH-LEASE/DESIGN.md §1.5); the Pad shows no Watch strip otherwise.
        #[qinvokable]
        fn pad_watch_offered(self: Pin<&mut CallController>) -> bool;
        /// QML: callctl.watchHear(on) — watching: hear the call here or not (off also mutes the mic if talking).
        #[qinvokable]
        fn watch_hear(self: Pin<&mut CallController>, on: bool);
        /// QML: callctl.switchCall(roomId) — 10.0: leave the current call (if any) and join
        /// `roomId` the moment the teardown completes; joins directly when not in a call.
        #[qinvokable]
        fn switch_call(self: Pin<&mut CallController>, room_id: &QString);
        #[qinvokable]
        fn share_screen(self: Pin<&mut CallController>);
        /// Windows share picker feed: capturable monitors + windows as JSON
        /// `[{kind:"monitor"|"window", handle:"<int>", label}]`. Returns `[]` on Linux
        /// (the portal pops its own system picker there), which is also QML's cue to
        /// call shareScreen() instead of opening the in-app picker.
        #[qinvokable]
        fn share_sources(self: Pin<&mut CallController>) -> QString;
        /// Start a screen share from a picker selection (kind + handle straight from a
        /// shareSources() entry). Windows-only in practice; no-op on Linux.
        #[qinvokable]
        fn share_screen_source(self: Pin<&mut CallController>, kind: &QString, handle: &QString);
        #[qinvokable]
        fn stop_screen(self: Pin<&mut CallController>);
        /// 12.3.1 (share_sound): the share picker's Start sharing. The screen share starts first; the picked sound
        /// (`audio`, "" = No audio) starts only once the video is published, in the same step with the call locked,
        /// and is owned by the screen share (ends with it). Linux: the portal picks the screen.
        #[qinvokable]
        fn share_screen_with_sound(self: Pin<&mut CallController>, audio: &QString);
        /// 12.3.1: the same from a shareSources() entry (Windows); no-op on Linux.
        #[qinvokable]
        fn share_screen_source_with_sound(self: Pin<&mut CallController>, kind: &QString, handle: &QString, audio: &QString);
        /// 12.3.1: a sound picked in the share picker: owned by the screen share while one is live (decided with the
        /// call locked), else the person's own (as startMusicSource).
        #[qinvokable]
        fn start_share_sound(self: Pin<&mut CallController>, node: &QString);
        /// 12.3.1: a pick in the share popover while a share start is on its way (video not out yet, or its sound still
        /// starting): it replaces the pressed one ("" = "No audio"). False = no such start (the popover's usual rules).
        #[qinvokable]
        fn pick_pending_share_sound(self: Pin<&mut CallController>, node: &QString) -> bool;
        /// 12.3.1 (release review #6a): QML: callctl.chooseShareSound(id) — a pick in the share popover. The popover only
        /// records the choice; what the pick does is decided here from the real state (share_sound::on_pick).
        #[qinvokable]
        #[cxx_name = "chooseShareSound"]
        fn choose_share_sound(self: Pin<&mut CallController>, node: &QString);
        #[qinvokable]
        fn toggle_mic(self: Pin<&mut CallController>);
        /// QML: callctl.setPushToTalk(on) — persisted. When on, the mic stays muted
        /// unless the hold key is down.
        // NB: the qproperty above already generates BOTH `set_push_to_talk` and a C++
        // `setPushToTalk`, so this action needs its own name on both sides. It does more
        // than the setter anyway: it persists the choice and applies it to the live mic.
        #[qinvokable]
        #[cxx_name = "applyPushToTalk"]
        fn enable_push_to_talk(self: Pin<&mut CallController>, on: bool);
        #[qinvokable]
        #[cxx_name = "restorePushToTalk"]
        fn restore_push_to_talk(self: Pin<&mut CallController>);
        /// QML: callctl.pttHold(down) — the hold key went down / came up.
        #[qinvokable]
        #[cxx_name = "pttHold"]
        fn ptt_hold(self: Pin<&mut CallController>, down: bool);
        /// QML: push to talk's key rules (ptt_rules.rs).
        #[qinvokable]
        #[cxx_name = "pttPressStarts"]
        fn ptt_press_starts(self: &CallController, key: &QString, text_focus: bool) -> bool;
        /// 4-1 / 4-2: QML: callctl.pttPressStartsExact(key, otherMods, textFocus, popup) — ptt_rules::press_starts_in (no
        /// other modifier, no popup owning the focus)
        #[qinvokable]
        #[cxx_name = "pttPressStartsExact"]
        fn ptt_press_starts_exact(self: &CallController, key: &QString, other_mods: bool, text_focus: bool, popup: bool) -> bool;
        #[qinvokable]
        #[cxx_name = "pttChordEnds"]
        fn ptt_chord_ends(self: &CallController, held: &QString) -> bool;
        /// A22.1: QML: callctl.pttHint(key) — the "you're muted" bubble under push to talk (ptt_rules::muted_hint)
        #[qinvokable]
        #[cxx_name = "pttHint"]
        fn ptt_hint(self: &CallController, key: &QString) -> QString;
        /// LAB gates only (paddrive force-drop; refused in a release): a recoverable terminal drop of the call now
        #[qinvokable]
        #[cxx_name = "labForceDrop"]
        fn lab_force_drop(self: &CallController) -> bool;
        /// QML: callctl.labMicLateHold(ms) — R2's lab gate (TINHAT_LABDRIVE_MICHOLD; compiled only outside a release):
        /// the next late mic task waits `ms` before it takes the call lock. false = refused (always in a release).
        #[qinvokable]
        #[cxx_name = "labMicLateHold"]
        fn lab_mic_late_hold(self: &CallController, ms: i32) -> bool;
        /// D02.3: QML: callctl.carryTile(participant, kind, until, tilesJson, now) — the tile a held pin / full screen moves
        /// to after a blip ("" = none yet; tilecarry.rs, shared vectors)
        /// A13.0: QML: callctl.micMeterHint() — the line under a meter that shows no level (why the last start failed;
        /// meter_hint.rs, shared vectors)
        #[qinvokable]
        #[cxx_name = "micMeterHint"]
        fn mic_meter_hint(self: &CallController) -> QString;
        #[qinvokable]
        #[cxx_name = "carryTile"]
        fn carry_tile(self: &CallController, participant: &QString, kind: &QString, until: f64, tiles: &QString, now: f64) -> QString;
        /// Explicitly set mic muted (NOT a toggle) + apply to the live call — idempotent, and
        /// always drives the gst pipeline to the right state (a force-unmute guarantees Playing,
        /// so AFK/BRB return reliably resumes capture). QML: forceMicMuted(bool).
        #[qinvokable]
        fn force_mic_muted(self: Pin<&mut CallController>, muted: bool);
        /// Re-enumerate audio output sinks into `outputs`.
        #[qinvokable]
        fn refresh_outputs(self: Pin<&mut CallController>);
        /// Route remote call audio to a sink node (empty = system default).
        #[qinvokable]
        fn set_output(self: Pin<&mut CallController>, node: &QString);
        /// Re-enumerate audio input mics into `inputs`.
        #[qinvokable]
        fn refresh_inputs(self: Pin<&mut CallController>);
        /// Capture the mic from a source node (empty = system default); applies live.
        #[qinvokable]
        fn set_input(self: Pin<&mut CallController>, node: &QString);
        /// Re-enumerate cameras (Video/Source) into `cameras`.
        #[qinvokable]
        fn refresh_cameras(self: Pin<&mut CallController>);
        /// Capture from a camera device.path (empty = first camera); applies live.
        #[qinvokable]
        fn set_camera(self: Pin<&mut CallController>, node: &QString);
        /// Toggle the local camera on/off (publish + self-view / unpublish).
        #[qinvokable]
        fn toggle_camera(self: Pin<&mut CallController>);
        /// Attach the QML video tile named `id` (a GstGLQt6VideoItem) to its gst
        /// pipeline. Returns true once attached; QML retries until then.
        #[qinvokable]
        fn attach_video(self: Pin<&mut CallController>, id: &QString) -> bool;
        /// Attach tile `tile_id`'s pipeline to an ARBITRARY QML container named
        /// `container` instead of the in-grid tile. NOTE: the PiP pop-out no longer uses
        /// this (it is a CPU viewer — see pip_start); kept for future cross-container
        /// re-points, which REBUILD the pipeline via the shared attach core.
        #[qinvokable]
        fn attach_video_to(
            self: Pin<&mut CallController>,
            tile_id: &QString,
            container: &QString,
        ) -> bool;
        /// #9 Pause-hidden: PAUSE (true) or resume (false) every REMOTE video tile's gst
        /// pipeline — called when the window is minimized/hidden so we stop wasting GPU/decode
        /// on video nobody can see. Skips the local self-view. Safe to call repeatedly.
        #[qinvokable]
        fn pause_remote_tiles(self: Pin<&mut CallController>, paused: bool);
        /// 11.0 (GPU.md §2.11, R17): the app-wide RENDER state ("focused" | "unfocused" | "hidden" — 10.8.1: an
        /// unfocused window arrives as "focused" unless the saver is on) and Settings → Appearance → Performance →
        /// "Save GPU while Tin Hat isn't focused" (default off): unfocused + saver = cameras on the server's LOW layer
        /// at ≤ 15 fps (shares unchanged) and the self-view paused on its last frame; hidden = remote video released at
        /// the SFU unless a visible pop-out shows it, the self-view paused; focused = everything back at once. Safe to
        /// call repeatedly (also re-applies the self-view pause to a pipeline that appeared meanwhile).
        #[qinvokable]
        fn set_window_state(self: Pin<&mut CallController>, state: &QString, saver_on: bool);
        /// 11.0 (GPU.md §2.11): the tile ids a visible pop-out window (PiP) shows, as a JSON array.
        #[qinvokable]
        fn set_popout_tiles(self: Pin<&mut CallController>, ids_json: &QString);
        /// #9 PiP pop-out (CPU viewer): start feeding tile `tile_id`'s track to the pop-out
        /// window's PipVideoItem (a second libwebrtc sink + libyuv -> RGBA; the grid tile's
        /// GL pipeline is untouched). Returns false until the tile's track handle exists —
        /// the PiP window retries. Idempotent.
        #[qinvokable]
        fn pip_start(self: Pin<&mut CallController>, tile_id: &QString) -> bool;
        /// #9 PiP pop-out: stop the viewer tap (pop-out closed). Idempotent.
        #[qinvokable]
        fn pip_stop(self: Pin<&mut CallController>, tile_id: &QString);
        /// Set + persist screen-share quality (resolution cap / fps / bitrate kbps).
        /// Takes effect on the next share. (Named apply_* to avoid colliding with the
        /// share_quality qproperty's auto-generated setter.)
        #[qinvokable]
        fn apply_share_quality(
            self: Pin<&mut CallController>,
            max_w: u32,
            max_h: u32,
            fps: u32,
            bitrate_kbps: u32,
        );
        /// Set + persist just the screen-share encoder (0 = NVENC H.264 / GPU,
        /// 1 = software VP9). Takes effect on the next share.
        #[qinvokable]
        fn apply_share_encoder(self: Pin<&mut CallController>, encoder: i32);
        /// QML: callctl.applyShareEffort(tag) — GPU share encoder effort "quality" | "light" (12.2.2); a live share is
        /// re-published so its encoder takes it.
        #[qinvokable]
        fn apply_share_effort(self: Pin<&mut CallController>, tag: &QString);
        /// QML: callctl.runConnectionTest() — 20s max-throughput probe (Settings → Calls).
        /// (The missing #[qinvokable] here shipped 0.3.3/0.3.4 with a dead button —
        /// "is not a function" TypeError, caught by a shipped log.)
        #[qinvokable]
        fn run_connection_test(self: Pin<&mut CallController>);
        /// Mirror the persisted screen-share quality into `shareQuality` for QML.
        #[qinvokable]
        fn refresh_share_quality(self: Pin<&mut CallController>);
        /// QML: callctl.gpuSetupHint() — Settings → Calls note when this machine's NVIDIA GPU can't be reached from
        /// the Flatpak (GL.nvidia extension for the running driver missing, or no /dev/nvidia-uvm); "" = nothing to say.
        #[qinvokable]
        fn gpu_setup_hint(self: &CallController) -> QString;
        /// QML: callctl.probeShareHwEncoder() — find this PC's hardware share encoder once (the share ladder's own
        /// checks, off the UI thread) and set `shareHwEncoder`; Settings → Calls and the share menu call it on open.
        #[qinvokable]
        fn probe_share_hw_encoder(self: Pin<&mut CallController>);
        /// QML: callctl.shareCaptureMode() — Settings → Calls → Screen capture: Linux "auto" | "zerocopy" | "compatible",
        /// Windows (item G) "auto" | "compatible" (= the 12.2.2 path).
        #[qinvokable]
        fn share_capture_mode(self: &CallController) -> QString;
        /// QML: callctl.applyShareCaptureMode(tag) — save the screen-capture choice; a live share restarts on it.
        #[qinvokable]
        fn apply_share_capture_mode(self: Pin<&mut CallController>, tag: &QString);
        /// QML: callctl.shareCaptureApi() — Settings → Calls → Capture method (Windows, item G): "auto" | "wgc" | "dxgi".
        #[qinvokable]
        fn share_capture_api(self: &CallController) -> QString;
        /// QML: callctl.applyShareCaptureApi(tag) — save the capture method; a live share restarts on it.
        #[qinvokable]
        fn apply_share_capture_api(self: Pin<&mut CallController>, tag: &QString);
        /// QML: callctl.shareCaptureApiAuto() — what "Automatic" capture method means in this build: "wgc" | "dxgi".
        #[qinvokable]
        fn share_capture_api_auto(self: &CallController) -> QString;
        /// QML: callctl.applyCamEncoder(tag) — camera encoder "auto" | "gpu" | "cpu" (12.2.2); a live camera is
        /// re-published on it.
        #[qinvokable]
        fn apply_cam_encoder(self: Pin<&mut CallController>, tag: &QString);
        /// Set + persist the CAMERA publish quality (resolution / fps / bitrate kbps).
        /// A live camera is re-published so it applies mid-call (encoding is locked at
        /// publish time — a capture-only restart can't change it).
        #[qinvokable]
        fn apply_cam_quality(
            self: Pin<&mut CallController>,
            w: u32,
            h: u32,
            fps: u32,
            bitrate_kbps: u32,
        );
        /// Set + persist camera simulcast (adaptive layers; NVENC/GPU publishes only).
        /// A live camera is re-published so it applies mid-call.
        #[qinvokable]
        fn apply_cam_simulcast(self: Pin<&mut CallController>, on: bool);
        /// Mirror the persisted camera quality into `camQuality` for QML.
        #[qinvokable]
        fn refresh_cam_quality(self: Pin<&mut CallController>);
        /// Set + persist the incoming-video quality cap ("auto"|"high"|"medium"|"low")
        /// and re-signal every subscribed tile at the SFU.
        #[qinvokable]
        fn apply_recv_quality(self: Pin<&mut CallController>, mode: &QString);
        /// Mirror the persisted incoming-video cap into `recvQuality` for QML.
        #[qinvokable]
        fn refresh_recv_quality(self: Pin<&mut CallController>);
        /// Per-tile in-app visibility (AFK cut etc.): SFU-pause/resume ONE remote tile's
        /// video (UpdateTrackSettings{disabled}) — a real bandwidth stop, unlike the
        /// local gst pause. No-op for unknown/self tiles.
        #[qinvokable]
        fn set_tile_video_hidden(self: Pin<&mut CallController>, id: &QString, hidden: bool);
        /// Watch (and hear) a share its owner flagged "recording only", or stop again.
        #[qinvokable]
        fn set_tile_tuned_in(self: Pin<&mut CallController>, id: &QString, tuned: bool);
        /// PAD-PHONE Step A: show this camera of its person (one of a person tile's alts)
        #[qinvokable]
        fn pick_camera(self: Pin<&mut CallController>, id: &QString);
        /// Flag OUR share as recording-only (announced to peers now if sharing).
        #[qinvokable]
        fn apply_share_recording_only(self: Pin<&mut CallController>, on: bool);
        /// Refresh `recOnlyFlags` (the mirror timer calls this; flags flip without a
        /// tile-list change).
        #[qinvokable]
        fn refresh_rec_only_flags(self: Pin<&mut CallController>);
        /// Game chat on/off — my mic stays live to the room but peers who are ALSO in
        /// game chat don't hear it here (announced to peers; late joiners get a re-send).
        #[qinvokable]
        fn apply_game_chat(self: Pin<&mut CallController>, on: bool);
        /// Refresh `gameChatPeers` / `gameChat` (the mirror timer calls this).
        #[qinvokable]
        fn refresh_game_chat(self: Pin<&mut CallController>);
        /// 9.4 corners: pull `target` (a full identity or a bare mxid) aside into my corner (a
        /// new one if I am in none). Returns "" on success, else the reason to show.
        #[qinvokable]
        #[cxx_name = "pullAside"]
        fn pull_aside(self: Pin<&mut CallController>, target: &QString) -> QString;
        /// 9.4: join the corner `target` is in. "" on success, else the reason.
        #[qinvokable]
        #[cxx_name = "joinCorner"]
        fn join_corner(self: Pin<&mut CallController>, target: &QString) -> QString;
        /// 9.4: leave my corner (the yellow button).
        #[qinvokable]
        #[cxx_name = "leaveCorner"]
        fn leave_corner(self: Pin<&mut CallController>);
        /// 9.4: mirror tick — refresh `cornerJson`, drop out of an empty corner after the grace
        /// period, and publish whatever the streamer queued (corner and game-chat swaps).
        #[qinvokable]
        #[cxx_name = "refreshCorners"]
        fn refresh_corners(self: Pin<&mut CallController>);
        /// The user is (not) watching this share tile — its owner's share audio
        /// plays only while at least one of their share tiles is watched.
        #[qinvokable]
        fn set_tile_watched(self: Pin<&mut CallController>, id: &QString, watched: bool);
        /// Manual per-tile quality pick (the hover dropdown, YouTube-style):
        /// mode = "auto" | "180" | "360" | "720" | "1080". Beats the global
        /// recvQuality AND the tile-size heuristic; unlike auto it also applies
        /// to screenshares (an explicit choice, not an accidental blur).
        #[qinvokable]
        fn apply_tile_quality(self: Pin<&mut CallController>, id: &QString, mode: &QString);
        /// The current manual pick for a tile ("auto" when none) — dropdown checkmark.
        #[qinvokable]
        fn tile_quality(self: Pin<&mut CallController>, id: &QString) -> QString;
        /// Per-tile rendered size (physical px): ask the SFU for the closest simulcast
        /// rung / SVC layer for this tile (quantized; only re-signals on bucket change).
        #[qinvokable]
        fn set_tile_video_size(self: Pin<&mut CallController>, id: &QString, w: u32, h: u32);
        /// The tile's thZoom/thPan/thFill changed — re-apply the video geometry.
        #[qinvokable]
        fn relayout_tile_video(self: Pin<&mut CallController>, id: &QString);
        /// #7 MUSIC: publish a longer-lived "music" 2nd audio track from `url` (an http(s)
        /// URL or a `file://` path) into the active call. NO-OP (status) if not in a call.
        #[qinvokable]
        fn start_music(self: Pin<&mut CallController>, url: &QString);
        /// #7 MUSIC: stop the music stream (unpublish the 2nd track). Idempotent.
        #[qinvokable]
        fn stop_music(self: Pin<&mut CallController>);
        /// #7 MUSIC: reconcile `musicPlaying` with the streamer's actual aux-track state, so a
        /// finite music file that finishes on its own (EOS auto-unpublish, no stop click) clears
        /// the flag. Polled from QML's 120ms mirror. Cheap (a mutex peek); no-op while consistent.
        #[qinvokable]
        fn refresh_music_state(self: Pin<&mut CallController>);
        /// PAD-PHONE Step B: my own person's server-vouched Pad Mic connections with an UNMUTED mic publication in this
        /// call (a JSON array of identities).
        #[qinvokable]
        fn own_pad_mics(self: &CallController) -> QString;
        /// PAD-PHONE Step B (mic_handoff.rs): `takeover.mic` ran for Pad session `sid` (on = take, off = give back).
        #[qinvokable]
        fn pad_take(self: Pin<&mut CallController>, on: bool, sid: &QString);
        /// The receiver's release of session `sid`'s hold (its session ended, or an acquisition it couldn't commit).
        #[qinvokable]
        fn pad_take_released(self: Pin<&mut CallController>, sid: &QString);
        /// "Take the mic back": the one deferred handoff (as every unmute while the phone has the mic).
        #[qinvokable]
        fn take_mic_back(self: Pin<&mut CallController>);
        /// The handoff's clock (QML, every 500 ms in a call): the deferred restore, the auto rule. Returns held.
        #[qinvokable]
        fn handoff_tick(self: Pin<&mut CallController>) -> bool;
        /// Emitted when a REMOTE participant joins / leaves the call — QML plays the themed
        /// join/leave chime. (The local user's own join doesn't raise these.)
        #[qsignal]
        fn participant_joined(self: Pin<&mut CallController>, identity: QString);
        #[qsignal]
        fn participant_left(self: Pin<&mut CallController>, identity: QString);
        /// PAD-PHONE Step B (2026-11-06): the call chime, decided per PERSON (persontiles::PersonChimes): "join" /
        /// "leave". A Pad connection of someone already in the call (or a phone switching modes) never chimes.
        #[qsignal]
        fn person_chime(self: Pin<&mut CallController>, kind: QString);
        /// #7 RNNoise: enable/disable mic noise-cancellation (default OFF; persisted).
        /// Rebuilds the mic capture pipeline mid-call so it takes effect immediately.
        /// (Named apply_* so it doesn't collide with the mic_denoise qproperty setter.)
        #[qinvokable]
        fn apply_mic_denoise(self: Pin<&mut CallController>, on: bool);
        /// QML: callctl.applyMicAec(on) — toggle acoustic echo cancellation; applies to a
        /// LIVE call at once (rebuilds the AEC module, re-points mic + playback).
        #[qinvokable]
        fn apply_mic_aec(self: Pin<&mut CallController>, on: bool);
        /// QML: callctl.refreshMicAec() — mirror the persisted AEC toggle into `micAec`.
        #[qinvokable]
        fn refresh_mic_aec(self: Pin<&mut CallController>);
        /// QML: applyEcOutputs(json) — 0.8.33: persist the speaker-output list the canceller
        /// listens to (JSON [node…]; [] = Tin Hat's own output) and rebind it live.
        #[qinvokable]
        fn apply_ec_outputs(self: Pin<&mut CallController>, json: &QString);
        /// #7 RNNoise: load the persisted denoise toggle into `micDenoise` for QML.
        #[qinvokable]
        fn refresh_mic_denoise(self: Pin<&mut CallController>);
        /// libwebrtc auto-gain-control: set + persist (SEPARATE from noise-suppression).
        /// Re-publishes the live mic so it applies mid-call (AGC is a source ctor option).
        #[qinvokable]
        fn apply_mic_agc(self: Pin<&mut CallController>, on: bool);
        /// Noise-suppression MODE ("off" | "standard" | "strong"): set + persist, then rebuild
        /// the live mic capture (both modes are pipeline stages) preserving mute. (0.8.25)
        #[qinvokable]
        fn apply_mic_ns_mode(self: Pin<&mut CallController>, mode: &QString);
        /// Load the persisted AGC + NS toggles into `micAgc` / `micNs` for QML.
        #[qinvokable]
        fn refresh_mic_apm(self: Pin<&mut CallController>);
        /// #1 MUSIC: re-enumerate shareable audio sources (sink monitors + inputs) into
        /// `audioSources`, and mirror the persisted choice into `musicSourceName`.
        #[qinvokable]
        fn refresh_audio_sources(self: Pin<&mut CallController>);
        /// #1 MUSIC: start (or replace) the music 2nd-track captured from a chosen PipeWire
        /// source `node` (empty = reuse the persisted source). Persists the choice. NO-OP
        /// (status) if not in a call.
        #[qinvokable]
        fn start_music_source(self: Pin<&mut CallController>, node: &QString);
        /// #4 AFK/BRB: cut/restore INCOMING call media so an away user can't hear the call.
        /// `on=true` mutes all remote audio (reversibly, won't stomp a #5 per-user mute);
        /// `on=false` restores only what AFK muted. Reapplied while AFK as tracks subscribe.
        #[qinvokable]
        fn set_away_privacy(self: Pin<&mut CallController>, on: bool);
        /// Deafen: mute ALL incoming call audio (output). Independent of AFK; composes with
        /// per-user (#5) mutes via the streamer's reversible reconcile. Transient (not persisted).
        /// Named apply_* so it doesn't collide with the `deafened` qproperty's auto setter.
        #[qinvokable]
        fn apply_deafen(self: Pin<&mut CallController>, on: bool);
        /// Noise-cancel before/after meter: start/stop a STANDALONE mic monitor pipeline (works
        /// outside a call) that publishes pre- and post-denoise RMS into micLevelPre / micLevel.
        /// No-op (and harmless) if a call's mic is already feeding the levels.
        #[qinvokable]
        fn start_mic_monitor(self: Pin<&mut CallController>);
        #[qinvokable]
        fn stop_mic_monitor(self: Pin<&mut CallController>);
        /// Speaker level meter: start/stop a STANDALONE output monitor that taps the selected
        /// sink's `.monitor` and publishes its RMS into outputLevel. Works outside a call; the
        /// settings Audio pane opens/closes it. No-op (harmless) if already running/stopped.
        #[qinvokable]
        fn start_output_monitor(self: Pin<&mut CallController>);
        #[qinvokable]
        fn stop_output_monitor(self: Pin<&mut CallController>);
        /// #B: poll the streamer's live audio levels into `audioLevels` (JSON) + `micLevel`,
        /// driving the per-name waveform bars. Only writes on a change (quiet when idle).
        /// Cheap mutex peeks; called from QML's 120ms mirror while in a call.
        #[qinvokable]
        fn refresh_audio_levels(self: Pin<&mut CallController>);
        /// Apply the event drain's authoritative call-tiles JSON to the `videoTiles`
        /// qproperty if it changed. Polled from QML's 120ms mirror so the video grid
        /// self-heals if a queued tile closure was ever dropped (a rejoin race). Quiet
        /// when unchanged (cf. refresh_audio_levels).
        #[qinvokable]
        fn refresh_video_tiles(self: Pin<&mut CallController>);
        /// RBAC: mute `identity`'s mic for everyone (server-enforced). Returns "" when the
        /// request went out (the network part reports through `status` on success and
        /// `lastError`/`errorRev` on failure), else the reason it was refused locally.
        /// `identity` is a LiveKit identity (`@u:server:DEVICE`); a bare mxid resolves to
        /// that user's first device in the call.
        #[qinvokable]
        fn server_mute(self: Pin<&mut CallController>, identity: &QString) -> QString;
        /// RBAC: undo a server mute. Same contract as serverMute.
        #[qinvokable]
        fn server_unmute(self: Pin<&mut CallController>, identity: &QString) -> QString;
        /// RBAC: disconnect `identity` from the call (server-enforced). Same contract.
        #[qinvokable]
        fn disconnect_participant(self: Pin<&mut CallController>, identity: &QString) -> QString;
        /// RBAC: recompute callPermsJson / canModerateCall now (also done on join, on every
        /// participant join and every 30 s while in a call).
        #[qinvokable]
        fn refresh_call_perms(self: Pin<&mut CallController>);
        /// 12.1.17: I'm server-muted — ask the moderators to unmute me (a `tinhat.unmute_ask` packet, rate-limited:
        /// unmuteask.rs ASK_COOLDOWN_MS). Returns "" when it went out (status "Asked to be unmuted"), else why not.
        #[qinvokable]
        fn ask_to_unmute(self: Pin<&mut CallController>) -> QString;
        /// 12.1.17: the ask button's text right now ("Ask to be unmuted" / "Asked — ask again in N s").
        #[qinvokable]
        fn unmute_ask_label(self: &CallController) -> QString;
        /// 12.1.17: ms left on the ask cooldown (0 = the button works).
        #[qinvokable]
        fn unmute_ask_cooldown(self: &CallController) -> i32;
        /// 12.1.17: the queued toasts whose button unmutes someone (the mute's Undo, an ask's Unmute), oldest first:
        /// `[{"text","action","target","room","ms"}]`; empties the queue. QML reads it when unmuteToastRev moves.
        #[qinvokable]
        fn take_unmute_toasts(self: Pin<&mut CallController>) -> QString;
        /// 12.1.17: a toast's button: unmute `target` only in call `gen` (the toast's own) AND only while the mutes it
        /// was made for are unchanged (`revs` = the toast's own `[[identity, revision], …]`; Stage B); else why not.
        #[qinvokable]
        fn unmute_from_toast(self: Pin<&mut CallController>, target: &QString, gen: &QString, revs: &QString) -> QString;
        /// 10.5: the pills' one-click fix for the SYSTEM sound settings — unmute (and raise from
        /// 0 %) the input (`output` false) or the output (`output` true). Linux (pactl); no-op elsewhere.
        #[qinvokable]
        fn fix_system_level(self: Pin<&mut CallController>, output: bool);
        /// 10.5: "The call isn't getting your mic" → publish the mic again, now.
        #[qinvokable]
        fn reconnect_mic(self: Pin<&mut CallController>);
        /// 10.5: the Fix on a tile that says we can't hear `identity` — rebuild that playback now.
        #[qinvokable]
        fn heal_peer_audio(self: Pin<&mut CallController>, identity: &QString);
        /// 10.5: the echo pill's "Add <output> to echo cancellation" (keeps the call's own output).
        #[qinvokable]
        fn add_ec_output(self: Pin<&mut CallController>, node: &QString);
        /// 11.3 same room: ask `target` (identity or mxid) to link up. "" on success, else the reason.
        #[qinvokable]
        #[cxx_name = "sameRoomLink"]
        fn same_room_link(self: Pin<&mut CallController>, target: &QString) -> QString;
        /// 11.3: unlink from everyone in my room.
        #[qinvokable]
        #[cxx_name = "sameRoomUnlink"]
        fn same_room_unlink(self: Pin<&mut CallController>);
        /// 11.3 QOL: take back my pending "link up?" ask (the pending pill's Cancel).
        #[qinvokable]
        #[cxx_name = "sameRoomCancel"]
        fn same_room_cancel(self: Pin<&mut CallController>);
        /// 11.3: answer the "X says you're in the same room" card.
        #[qinvokable]
        #[cxx_name = "sameRoomAnswer"]
        fn same_room_answer(self: Pin<&mut CallController>, yes: bool);
        /// 11.3: hear the call on this device (true) or through a linked peer's speakers (false).
        #[qinvokable]
        #[cxx_name = "sameRoomHearThrough"]
        fn same_room_hear_through(self: Pin<&mut CallController>, on_this_device: bool);
        /// 11.3: forget a remembered pair (Settings › Audio › Same room).
        #[qinvokable]
        #[cxx_name = "sameRoomForget"]
        fn same_room_forget(self: Pin<&mut CallController>, mxid: &QString);
        /// 11.3: the remembered pairs `{"<mxid>":{"spk":bool,"at":ms},…}`.
        #[qinvokable]
        #[cxx_name = "sameRoomPairsJson"]
        fn same_room_pairs_json(self: Pin<&mut CallController>) -> QString;
        /// 11.3: the auto-link preference (persisted; `sameRoomAuto` mirrors it).
        #[qinvokable]
        #[cxx_name = "applySameRoomAuto"]
        fn apply_same_room_auto(self: Pin<&mut CallController>, on: bool);
        /// Calls round M1: the sheet's Join (`always` = "Always trust {host}": saved to account data first), then the
        /// join runs again with that service approved for this call.
        #[qinvokable]
        #[cxx_name = "confirmCallHost"]
        fn confirm_call_host(self: Pin<&mut CallController>, room_id: &QString, service_url: &QString, always: bool);
        /// Calls round M1: the sheet's Cancel — nothing is requested, nothing is sent.
        #[qinvokable]
        #[cxx_name = "cancelCallHost"]
        fn cancel_call_host(self: Pin<&mut CallController>);
        /// Settings › Calls: re-read the trusted call hosts into callHostsJson.
        #[qinvokable]
        #[cxx_name = "refreshCallHosts"]
        fn refresh_call_hosts(self: Pin<&mut CallController>);
        /// Settings › Calls: stop trusting `host` (account data; callHostsJson follows).
        #[qinvokable]
        #[cxx_name = "removeCallHost"]
        fn remove_call_host(self: Pin<&mut CallController>, host: &QString);
    }

    impl cxx_qt::Threading for CallController {}
}

#[derive(Default)]
pub struct CallControllerRust {
    call_host_prompt: QString, // calls round M1: the "hosted elsewhere" sheet ("" = none)
    call_hosts_json: QString,  // calls round M1: the trusted call hosts (Settings › Calls)
    same_room_json: QString, // 11.3 same room (mirror of tinhat_streamer::same_room_json)
    same_room_auto: bool,    // 11.3 same room: auto-link preference
    in_call: bool,
    connecting: bool,
    sharing: bool,
    mic_muted: bool,
    push_to_talk: bool,
    ptt_speaking: bool,
    status: QString,
    conn_test: QString,
    room_id: QString,
    outputs: QString,
    output_name: QString,
    inputs: QString,
    input_name: QString,
    video_tiles: QString,
    rec_active: bool,
    camera_on: bool,
    cameras: QString,
    camera_name: QString,
    share_quality: QString,
    share_effort: QString, // 12.2.2: GPU share encoder effort mirror ("quality" / "light")
    share_hw_encoder: QString, // 12.2.3: this PC's hardware share encoder key ("" until probed)
    cam_encoder: QString,  // 12.2.2: camera encoder choice mirror ("auto" / "gpu" / "cpu")
    cam_quality: QString,  // "W H FPS KBPS SIM01" camera publish quality mirror
    recv_quality: QString, // "auto"|"high"|"medium"|"low" incoming-video cap mirror
    music_playing: bool,
    music_owned: bool,        // 12.3.1 (share_sound)
    sound_notice_rev: i32,    // 12.3.1 (share_sound): "your sound is still shared" notices
    aux_unconfirmed_seen: u64, // 12.3.1 (fail closed): the streamer's aux_unconfirmed_rev last shown
    mic_denoise: bool,
    mic_aec: bool,
    mic_agc: bool,
    mic_ns_mode: QString,
    selfview_gen: u32,
    nc_available: bool,
    ec_degraded: bool,
    ec_note: QString,
    ec_outputs: QString, // 0.8.33: JSON [node…] speaker outputs for the echo reference
    aec_engine: QString,
    mic_silent: bool,
    output_missing: bool,
    audio_sources: QString,
    music_source_name: QString,
    audio_apps: QString,
    share_rec_only: bool,
    rec_only_flags: QString,
    game_chat: bool,
    game_chat_peers: QString,
    corner_json: QString,
    audio_levels: QString, // #B JSON [{user,category,rms}]
    mic_level: QString,    // #B local mic RMS as a string ("0.0".."1.0")
    mic_level_pre: QString, // PRE-denoise mic RMS (noise-cancel before/after meter)
    output_level: QString,  // speaker/sink RMS as a string ("0.0".."1.0")
    speakers: QString,      // {"me":identity,"active":[identities]} SFU active-speaker list
    publish_stats: QString, // outgoing stream health JSON (see streamer publish_stats_json)
    hanging_up: bool,      // leave teardown in progress; rejoin blocked until done
    deafened: bool,        // all incoming call audio muted (output deafen)
    watching: bool,        // Pad QOL: joined to watch
    no_capture: bool,      // Pad QOL: watching, mic not chosen (tinhat_streamer::capture_barred)
    reconnecting: bool,    // SFU connection dropped, auto-reconnecting
    call_failed: bool,     // call ended unexpectedly (terminal disconnect)
    fail_reason: QString,  // 10.1 (TH-CALL-03): why the last join failed, for the banner
    mic_monitoring: bool,  // standalone mic meter running (settings noise pane)
    output_monitoring: bool, // standalone speaker meter running (settings Audio pane)
    // RBAC (docs/RBAC.md §5.4)
    call_perms_json: QString, // {"<key>":bool,…} effective perms in the call room ("{}" outside a call)
    can_moderate_call: bool,  // callPerms.moderate_calls
    server_muted: bool,       // a moderator muted MY mic for everyone
    server_muted_by: QString, // their display name ("a moderator" when unknown)
    removed_by: QString,      // who disconnected me from the last call ("" otherwise)
    moderation_rev: i32,      // bumps when the server-muted map changes
    last_error: QString,      // last failed moderation action (user-facing)
    error_rev: i32,           // bumps on every last_error set
    unmute_asks_json: QString, // 12.1.17: hands up for me (JSON list of identities; "" = none)
    unmute_toast_rev: i32,    // 12.1.17: bumps when unmute toasts are queued
    hear_json: QString,       // 10.5 "can they hear me?" (streamer hear.rs)
}

/// Remote video tiles' gst pipeline pointers, keyed by tile id (== QML objectName),
/// populated by the call's event drain and read by `attach_video` on the Qt thread.
fn video_registry() -> &'static std::sync::Mutex<HashMap<String, usize>> {
    static R: OnceLock<std::sync::Mutex<HashMap<String, usize>>> = OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}

/// The authoritative video-tiles JSON for the current call, written SYNCHRONOUSLY by the
/// event drain (off the Qt thread, so it can't be dropped) and applied to the `videoTiles`
/// qproperty by the polled `refresh_video_tiles` invokable. This decouples the QML model
/// update from the one-shot `qt.queue` closures: if a closure is ever missed (a rejoin
/// race was observed where a queued tile-create closure never ran), the next 120ms poll
/// still publishes the correct tiles so the delegate appears and its attach Timer can
/// lazily build the pipeline. Empty string = "not set / leave handles it".
fn desired_video_tiles() -> &'static std::sync::Mutex<DesiredTiles> {
    static D: OnceLock<std::sync::Mutex<DesiredTiles>> = OnceLock::new();
    D.get_or_init(|| std::sync::Mutex::new(DesiredTiles::default()))
}

/// The desired tiles + (screen share P3) what they were folded from: the unfolded tiles `tiles_json_enriched` built and
/// the companion-pairs revision it folded them with. The 120 ms poll folds them again, under this same lock, whenever
/// the pairs' revision moved on (so a rebuild that raced a pairs change, or an orphan's unfold, is corrected there).
#[derive(Default)]
struct DesiredTiles {
    json: String,
    raw: Option<Vec<serde_json::Value>>,
    rev: u64,
    /// tile-avatars: the [`PERSONA_REV`] the names + pictures in `raw` were taken at
    persona: u64,
}

/// Publish tiles that weren't built by `build_tiles` ("[]" at a leave): nothing to fold again.
fn set_desired_tiles(json: &str) {
    let mut d = desired_video_tiles().lock().unwrap();
    d.json = json.to_string();
    d.raw = None;
}

/// Publish a build of `build_tiles`: its JSON with the unfolded tiles + the pairs' revision it was folded with, so the
/// poll can fold them again (screen share P3).
fn publish_desired(b: BuiltTiles) {
    let mut d = desired_video_tiles().lock().unwrap();
    d.json = b.json;
    d.raw = Some(b.raw);
    d.rev = b.rev;
    d.persona = b.persona;
}

/// Screen share P3: the companion pairs of the call in `active_call_room()` (`rtc::call_companions`), as `(room id,
/// revision, pairs)`, refreshed off the Qt thread with the names (each join), on every wake of the rotation driver
/// (membership changes) and with the 5 s peer rescan. The revision goes up with every change (never 0).
fn companion_pairs() -> &'static std::sync::Mutex<(String, u64, Vec<(String, String)>)> {
    static P: OnceLock<std::sync::Mutex<(String, u64, Vec<(String, String)>)>> = OnceLock::new();
    P.get_or_init(|| std::sync::Mutex::new((String::new(), 0, Vec::new())))
}
/// `(revision, pairs)` for the current call: `(0, [])` when the stored pairs were read for another room (or none yet).
pub(crate) fn current_companion_pairs() -> (u64, Vec<(String, String)>) {
    let cur = active_call_room().lock().unwrap().clone();
    let p = companion_pairs().lock().unwrap();
    if cur.as_deref() == Some(p.0.as_str()) { (p.1, p.2.clone()) } else { (0, Vec::new()) }
}
/// One build of the call's tiles: the folded JSON (what QML shows), the unfolded tiles and the companion-pairs revision
/// they were folded with (screen share P3; `publish_desired` keeps all three together).
struct BuiltTiles {
    json: String,
    raw: Vec<serde_json::Value>,
    rev: u64,
    persona: u64,
}
/// Re-read the room's companions (only kept while that room is still the call's).
async fn refresh_call_companions(room: &matrix_sdk::Room) {
    let rid = room.room_id().to_string();
    let pairs = crate::rtc::call_companions(room).await;
    if active_call_room().lock().unwrap().as_deref() != Some(rid.as_str()) {
        return; // the call moved on while we read
    }
    let mut cur = companion_pairs().lock().unwrap();
    if cur.0 != rid || cur.2 != pairs {
        eprintln!("[call] screen-share companions: {pairs:?}");
        let rev = cur.1 + 1;
        *cur = (rid, rev, pairs);
    }
}
/// The 120 ms poll: the desired tiles, folded again first when the pairs' revision moved on since they were built
/// (all under the desired-tiles lock, the pairs read inside it, so neither a rebuild publishing at the same moment nor
/// a newer revision is overwritten with an older one). Lock order: desired → active call room → pairs (those two are
/// only ever held for one statement elsewhere).
/// PAD-PHONE Step A: this viewer's camera pick per person (person mxid → camera tile id) + its revision.
fn cam_pick() -> &'static std::sync::Mutex<(u64, std::collections::HashMap<String, String>)> {
    static P: OnceLock<std::sync::Mutex<(u64, std::collections::HashMap<String, String>)>> = OnceLock::new();
    P.get_or_init(|| std::sync::Mutex::new((0, std::collections::HashMap::new())))
}
/// PAD-PHONE Step B: the call chimes per person — the rule's state and the identities in the call (me included).
fn person_chimes() -> &'static std::sync::Mutex<(crate::persontiles::PersonChimes, Vec<String>)> {
    static C: std::sync::OnceLock<std::sync::Mutex<(crate::persontiles::PersonChimes, Vec<String>)>> = std::sync::OnceLock::new();
    C.get_or_init(|| std::sync::Mutex::new((crate::persontiles::PersonChimes::default(), Vec::new())))
}
/// The call generation the chime state belongs to (bumped at each call's start and end).
static CHIME_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// P15: the push-to-talk press/release generation; a release tail mutes only if nothing was pressed or released since.
static PTT_TAIL_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn chime_now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}
fn chime_attrs(id: &str) -> std::collections::HashMap<String, String> {
    tinhat_streamer::participant_attributes(id)
}

/// The companions fold, then (Pad on the phone, Step A) one tile per person from the server's attributes.
fn fold_all(raw: Vec<serde_json::Value>, pairs: &[(String, String)]) -> Vec<serde_json::Value> {
    let own = my_call_identity();
    let folded = crate::companions::fold_tiles(raw, pairs, &own);
    let pick = cam_pick().lock().unwrap().1.clone();
    crate::persontiles::fold_persons(folded, &own, &|id| tinhat_streamer::participant_attributes(id), &pick)
}
/// The revision the tiles were folded at: the companion pairs', the participant attributes' and the camera pick's
/// (any of them moving refolds).
fn fold_rev(companion_rev: u64) -> u64 {
    companion_rev.wrapping_add(tinhat_streamer::participant_attrs_rev() << 32).wrapping_add(cam_pick().lock().unwrap().0 << 48)
}

fn desired_tiles_for_poll() -> String {
    let mut d = desired_video_tiles().lock().unwrap();
    let (rev, pairs) = current_companion_pairs();
    let rev = fold_rev(rev);
    // tile-avatars: names / pictures changed since these tiles were built → re-apply them and fold again
    let persona = PERSONA_REV.load(std::sync::atomic::Ordering::SeqCst);
    if d.persona != persona {
        if let Some(raw) = d.raw.as_mut() {
            apply_persona(raw);
        }
        d.persona = persona;
        d.rev = rev.wrapping_add(1); // force the refold below
    }
    if d.rev != rev {
        if let Some(raw) = d.raw.clone() {
            let folded = fold_all(raw, &pairs);
            if let Ok(json) = serde_json::to_string(&folded) {
                d.json = json;
            }
        }
        d.rev = rev;
    }
    d.json.clone()
}

/// Whether the standalone mic monitor is currently WANTED (noise panel open). Set by
/// start_mic_monitor, cleared by stop_mic_monitor. The async start re-checks this after
/// building so a close that races ahead of the build still tears the pipeline down.
fn mic_monitor_wanted() -> &'static std::sync::atomic::AtomicBool {
    static W: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    &W
}

/// Whether the standalone OUTPUT meter is currently WANTED (settings Audio pane open). Set by
/// start_output_monitor, cleared by stop_output_monitor. The async start re-checks this after
/// building so a close that races ahead of the build still tears the pipeline down.
fn output_monitor_wanted() -> &'static std::sync::atomic::AtomicBool {
    static W: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    &W
}

/// Serialize the tile list `[(id, participant)]` to the JSON the QML grid parses.
/// The local self-view tile id (objectName in the QML grid, looked up by the C++
/// attach). One per call — just another entry in the grid model + video_registry.
const SELFVIEW_ID: &str = "vid_selfview";

/// Whether the local self-view tile is currently in the grid (so the drain loop's
/// tile rebuild includes it). Set on JOIN — the tile is present for the whole call
/// (avatar placeholder until the camera turns on) — and cleared on leave.
/// 12.1.3: identities whose remote camera publication is muted (drawn as the avatar).
fn muted_cameras() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static M: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    M.get_or_init(Default::default)
}

fn selfview_active() -> &'static std::sync::atomic::AtomicBool {
    static A: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    &A
}

/// Add a `{id:"vid_selfview", participant:"You"}` entry to a tiles JSON array if not
/// present (prepended). Lets toggle_camera show the self-view without touching the
/// drain loop's remote-tile vec.
fn inject_selfview(json: &str) -> String {
    let mut arr: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    let exists = arr.iter().any(|v| v.get("id").and_then(|s| s.as_str()) == Some(SELFVIEW_ID));
    if !exists {
        arr.insert(0, serde_json::json!({ "id": SELFVIEW_ID, "participant": "You" }));
    }
    serde_json::to_string(&arr).unwrap_or_else(|_| "[]".to_string())
}

/// Remove the self-view entry from a tiles JSON array.
fn strip_selfview(json: &str) -> String {
    let arr: Vec<serde_json::Value> = serde_json::from_str(json).unwrap_or_default();
    let kept: Vec<serde_json::Value> = arr
        .into_iter()
        .filter(|v| v.get("id").and_then(|s| s.as_str()) != Some(SELFVIEW_ID))
        .collect();
    serde_json::to_string(&kept).unwrap_or_else(|_| "[]".to_string())
}

/// Cached display names for call participants, keyed by bare mxid (`@user:server`). Filled
/// asynchronously from the room member list so the synchronous tile rebuild can look names up
/// without blocking. Empty = fall back to the localpart in QML.
fn call_names() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static N: OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = OnceLock::new();
    N.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}
/// Headless gate for push-to-talk (QOL 3.4a). Pure decision table — no call, no audio
/// device, no keyboard:  TINHAT_PTT_TEST=1 ./tinhat
pub fn headless_ptt_test() -> bool {
    let mut fails = 0;
    let mut check = |label: &str, ok: bool| {
        eprintln!("[ptt] {} {label}", if ok { "PASS" } else { "FAIL" });
        if !ok { fails += 1; }
    };
    use crate::call_ctl::qobject::CallController as C;
    // With PTT off, the manual mute button is the only thing that decides.
    check("ptt off: unmuted stays unmuted", !C::ptt_target_muted(false, false, false));
    check("ptt off: muted stays muted", C::ptt_target_muted(false, false, true));
    // With PTT on, holding the key speaks and releasing it stops — regardless of what
    // the mute button was left on, which is the point: you cannot forget yourself live.
    check("ptt on, key down: speaking", !C::ptt_target_muted(true, true, false));
    check("ptt on, key up: muted", C::ptt_target_muted(true, false, false));
    check("ptt on overrides a stale unmute", C::ptt_target_muted(true, false, false));
    check("ptt on, key down beats a stale mute", !C::ptt_target_muted(true, true, true));
    eprintln!("[ptt] VERDICT: {}", if fails == 0 { "PASS" } else { "FAIL" });
    fails == 0
}

/// Persisted push-to-talk preference, a `tinhat/` config-dir flag file like every other toggle
/// (cf. notify.rs). Default OFF: a client that silently required a held key to be heard
/// would look broken to anyone who did not read release notes.
fn ptt_pref_path() -> std::path::PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| {
            std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config")
        });
    base.join("tinhat/push-to-talk")
}

pub(crate) fn ptt_pref() -> bool {
    std::fs::read_to_string(ptt_pref_path()).map(|s| s.trim() == "1").unwrap_or(false)
}

fn set_ptt_pref(on: bool) {
    let p = ptt_pref_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&p, if on { "1" } else { "0" });
    eprintln!("[ptt] push-to-talk {}", if on { "ON" } else { "OFF" });
}

/// 11.3 same room: "link up automatically with people I've linked with before" — a `tinhat/` config-dir flag file
/// like push-to-talk; ABSENT = on (the default), "0" = off.
fn same_room_auto_pref_path() -> std::path::PathBuf {
    ptt_pref_path().with_file_name("sameroom-auto")
}
pub(crate) fn same_room_auto_pref() -> bool {
    std::fs::read_to_string(same_room_auto_pref_path()).map(|s| s.trim() != "0").unwrap_or(true)
}
fn set_same_room_auto_pref(on: bool) {
    let p = same_room_auto_pref_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&p, if on { "1" } else { "0" });
    eprintln!("[sr] auto-link {}", if on { "ON" } else { "OFF" });
}

/// Resolved avatars for the people in this call: mxid -> local `file://` url, filled by
/// [`refresh_call_names`] alongside the display names. Empty = no photo set (or not
/// resolved yet), which QML renders as the generated fox/initial.
///
/// Without this the call grid had NO avatar data at all and EVERY participant fell back
/// to the placeholder, even though the room list resolved their real photo for the same
/// people at the same moment (QOL Phase 1.5.0).
fn call_avatars() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static A: OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = OnceLock::new();
    A.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

// ── RBAC: call moderation helpers (docs/RBAC.md §5.4) ───────────────────────────────

/// Mirror of `canModerateCall` for the async paths (the drain's auto re-enforcement runs
/// off the Qt thread and cannot read the property).
fn can_moderate_flag() -> &'static std::sync::atomic::AtomicBool {
    static F: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    &F
}

/// My effective permissions in `room_id` — (`{"<key>":bool,…}`, moderate_calls).
async fn compute_call_perms(room_id: &str) -> (String, bool) {
    let me = crate::session::client().and_then(|c| c.user_id().map(|u| u.to_string())).unwrap_or_default();
    if room_id.is_empty() || me.is_empty() {
        return ("{}".to_string(), false);
    }
    let p = crate::roles::effective_perms(room_id, &me).await;
    (p.json(), p.has("moderate_calls"))
}

/// Our own LiveKit identity (`@user:server:DEVICE`), "" when not signed in.
pub(crate) fn my_call_identity() -> String {
    let Some(c) = crate::session::client() else { return String::new() };
    format!(
        "{}:{}",
        c.user_id().map(|u| u.to_string()).unwrap_or_default(),
        c.device_id().map(|d| d.to_string()).unwrap_or_default()
    )
}
fn name_for_mxid(mxid: &str) -> String {
    call_names().lock().unwrap().get(mxid).cloned().unwrap_or_default()
}
fn localpart(mxid: &str) -> String {
    mxid.trim_start_matches('@').split(':').next().unwrap_or("").to_string()
}
/// A person's label for toasts: display name, else the mxid localpart.
fn person_label(identity: &str) -> String {
    let n = name_for(identity);
    if n.is_empty() { localpart(&mxid_of(identity)) } else { n }
}
/// "muted by <name>": the packet's own `name`, else the name we resolved for `by` (an
/// identity OR a bare mxid — the room state stores the latter), else "a moderator".
fn moderator_label(by: &str, by_name: &str) -> String {
    if !by_name.is_empty() {
        return by_name.to_string();
    }
    if !by.is_empty() {
        let n = name_for(by);
        if !n.is_empty() {
            return n;
        }
        let n = name_for_mxid(by);
        if !n.is_empty() {
            return n;
        }
    }
    "a moderator".to_string()
}
/// (serverMuted, serverMutedBy) for a tile identity.
fn server_mute_fields(identity: &str) -> (bool, String) {
    match tinhat_streamer::server_mute_info(identity) {
        Some((by, name)) => (true, moderator_label(&by, &name)),
        None => (false, String::new()),
    }
}

// ── 12.1.17 (D04.6): ask to be unmuted (unmuteask.rs; web moderation.ts) ────────────────────────────────
// All of it belongs to ONE call: `gen` = that call's CHIME_GEN (set on connect; NO_CALL between calls). Every async step
// carries the gen it started under and changes nothing unless it still matches, checked under the same lock.

const NO_CALL: u64 = u64::MAX;

struct UnmuteAsks {
    gen: u64,
    /// when I last asked (the cooldown)
    last_ask_ms: Option<i64>,
    /// asker identity -> when their hand went up (only asks I may answer)
    hands: std::collections::HashMap<String, i64>,
    /// asker identity -> when I last toasted their ask. Kept when they leave (a rejoin is no way around the toast
    /// gap); pruned once older than the gap.
    last_toast: std::collections::HashMap<String, i64>,
    /// askers with an ask being decided (a flood never runs more than one lookup each at a time)
    busy: std::collections::HashSet<String>,
    /// Stage B (#3): asker identity -> when their ask came in before I knew they were muted (the call server mutes them
    /// before the moderator's request returns and is announced); decided when their mute arrives, if still live
    /// (unmuteask::held_ask_live). At most one per asker, 64 at once; dropped when they leave / the call ends.
    held: std::collections::HashMap<String, i64>,
    /// the one timer that takes the next hand down is armed
    timer_armed: bool,
    /// toasts whose button unmutes someone, waiting for QML (takeUnmuteToasts)
    toasts: Vec<serde_json::Value>,
}
impl UnmuteAsks {
    fn new(gen: u64) -> Self {
        UnmuteAsks {
            gen,
            last_ask_ms: None,
            hands: Default::default(),
            last_toast: Default::default(),
            busy: Default::default(),
            held: Default::default(),
            timer_armed: false,
            toasts: Vec::new(),
        }
    }
}
fn unmute_asks() -> &'static std::sync::Mutex<UnmuteAsks> {
    static U: OnceLock<std::sync::Mutex<UnmuteAsks>> = OnceLock::new();
    U.get_or_init(|| std::sync::Mutex::new(UnmuteAsks::new(NO_CALL)))
}
fn wall_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}
/// The call the ask state belongs to (NO_CALL between calls).
fn asks_gen() -> u64 {
    unmute_asks().lock().unwrap().gen
}
/// Drop the hands that are down (unmuted, or older than HAND_MS), publish the rest (sorted JSON, "" = none), and keep
/// ONE timer armed for the next hand to go down. Nothing when `gen` is no longer the call's.
fn push_unmute_hands(qt: &cxx_qt::CxxQtThread<qobject::CallController>, gen: u64) {
    let now = wall_ms();
    let (json, next) = {
        let mut u = unmute_asks().lock().unwrap();
        if u.gen != gen {
            return;
        }
        u.hands.retain(|id, at| crate::unmuteask::hand_shown(*at, now, tinhat_streamer::server_mute_info(id).is_some()));
        let mut ids: Vec<&String> = u.hands.keys().collect();
        ids.sort();
        let json = if ids.is_empty() { String::new() } else { serde_json::to_string(&ids).unwrap_or_default() };
        let next = if !u.timer_armed { u.hands.values().min().map(|at| at + crate::unmuteask::HAND_MS - now) } else { None };
        if next.is_some() {
            u.timer_armed = true;
        }
        (json, next)
    };
    let _ = qt.queue(move |mut o| {
        if asks_gen() == gen && o.unmute_asks_json().to_string() != json {
            o.as_mut().set_unmute_asks_json(QString::from(&json));
        }
    });
    if let Some(ms) = next {
        let qt2 = qt.clone();
        crate::bridge::runtime().spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(ms.max(0) as u64 + 50)).await;
            {
                let mut u = unmute_asks().lock().unwrap();
                if u.gen != gen {
                    return; // that call is over: its timer ends here
                }
                u.timer_armed = false;
            }
            push_unmute_hands(&qt2, gen);
        });
    }
}
/// Queue a toast whose button unmutes `target` in call `gen` (the mute's Undo, an ask's Unmute) and tell QML. Over 32
/// queued, the oldest ASK toast goes first: an Undo is never dropped for asks. `revs` (12.1.17 Stage B): the mute
/// revisions it acts on, kept NOW (when it is made); the press acts only while they're unchanged.
#[allow(clippy::too_many_arguments)]
fn queue_unmute_toast(
    qt: &cxx_qt::CxxQtThread<qobject::CallController>,
    gen: u64,
    undo: bool,
    text: &str,
    action: &str,
    target: &str,
    ms: i64,
    revs: &[(String, u64)],
) {
    let revs = serde_json::to_string(revs).unwrap_or_else(|_| "[]".into());
    {
        let mut u = unmute_asks().lock().unwrap();
        if u.gen != gen {
            return;
        }
        u.toasts.push(serde_json::json!({ "text": text, "action": action, "target": target, "gen": gen.to_string(), "undo": undo, "ms": ms, "revs": revs }));
        if u.toasts.len() > 32 {
            let i = u.toasts.iter().position(|t| t["undo"] != serde_json::Value::Bool(true)).unwrap_or(0);
            u.toasts.remove(i);
        }
    }
    let _ = qt.queue(|mut o| {
        let r = *o.unmute_toast_rev();
        o.as_mut().set_unmute_toast_rev(r.wrapping_add(1));
    });
}
/// Someone asked to be unmuted: show it only if I may answer (unmuteask::ask_verdict). Never unmutes anyone.
async fn on_unmute_ask(qt: cxx_qt::CxxQtThread<qobject::CallController>, room_id: String, identity: String, gen: u64, kept: Vec<(String, u64)>) {
    let me = crate::session::client().and_then(|c| c.user_id().map(|u| u.to_string())).unwrap_or_default();
    let sender = mxid_of(&identity);
    let mine = crate::roles::effective_perms(&room_id, &me).await;
    let theirs = crate::roles::effective_perms(&room_id, &sender).await;
    let known = !room_id.is_empty() && !me.is_empty() && !sender.is_empty();
    let now = wall_ms();
    // the verdict and the toast-gap reservation in ONE lock (two asks decided at once never both toast), and only
    // while the call this ask came in is still the call
    let verdict = {
        let mut u = unmute_asks().lock().unwrap();
        if u.gen != gen {
            return; // the call ended while we looked (its busy mark went with it)
        }
        u.busy.remove(&identity);
        u.last_toast.retain(|_, at| (0..crate::unmuteask::TOAST_GAP_MS).contains(&(now - *at)));
        let input = crate::unmuteask::VerdictIn {
            sender_is_me: sender == me,
            sender_server_muted: tinhat_streamer::server_mute_info(&identity).is_some(),
            i_moderate: mine.has("moderate_calls"),
            my_rank: known.then_some(mine.rank),
            sender_rank: known.then_some(theirs.rank),
            last_toast_ms: u.last_toast.get(&identity).copied(),
            now_ms: now,
        };
        let v = crate::unmuteask::ask_verdict(&input);
        if v == "toast" || v == "hand" {
            if !u.hands.contains_key(&identity) && u.hands.len() >= 64 {
                "ignore:too-many-hands" // (a bound, not a rule: 64 hands up at once)
            } else {
                u.hands.insert(identity.clone(), now);
                if v == "toast" {
                    u.last_toast.insert(identity.clone(), now);
                }
                v
            }
        } else {
            v
        }
    };
    eprintln!("[moderation] {identity} asks to be unmuted -> {verdict}");
    if verdict != "toast" && verdict != "hand" {
        return;
    }
    push_unmute_hands(&qt, gen);
    if verdict == "toast" {
        let text = crate::unmuteask::words("askToast", &person_label(&identity));
        let action = crate::unmuteask::words("askToastAction", "");
        // Stage B: its Unmute acts only on the mute(s) the ask was made under (kept when it arrived)
        queue_unmute_toast(&qt, gen, false, &text, &action, &identity, 8000, &kept);
    }
}
/// Decide `identity`'s ask (one at a time per asker) in call `gen`. Its toast keeps `kept`: the revisions of the mute
/// the ask was made under (as the streamer RECEIVED the ask, or for a held ask the revision its mute event recorded).
fn decide_unmute_ask(qt: &cxx_qt::CxxQtThread<qobject::CallController>, room_id: &str, identity: String, gen: u64, kept: Vec<(String, u64)>) {
    let go = {
        let mut u = unmute_asks().lock().unwrap();
        u.gen == gen && u.busy.insert(identity.clone())
    };
    if go {
        crate::bridge::runtime().spawn(on_unmute_ask(qt.clone(), room_id.to_string(), identity, gen, kept));
    }
}
/// Stage B (#3): an ask from someone I don't know to be muted yet: held for ASK_HOLD_MS (bounded), never shown by itself.
fn hold_unmute_ask(identity: &str, gen: u64) {
    let mut u = unmute_asks().lock().unwrap();
    if u.gen == gen {
        crate::unmuteask::hold_put(&mut u.held, identity, wall_ms(), 64);
    }
}
/// Stage B (#3): `identity`'s mute is known now (`revs` = every revision as its mute event recorded it): a held ask of
/// theirs that is still live is decided like a fresh one, its toast keeping those revisions (never later ones).
fn release_held_unmute_ask(qt: &cxx_qt::CxxQtThread<qobject::CallController>, room_id: &str, identity: &str, gen: u64, revs: &[(String, u64)]) {
    let live = {
        let mut u = unmute_asks().lock().unwrap();
        if u.gen != gen {
            return;
        }
        crate::unmuteask::hold_take(&mut u.held, identity, wall_ms())
    };
    if live {
        if let Some(kept) = ask_kept(identity, revs, &unmute_scope(identity)) {
            decide_unmute_ask(qt, room_id, identity.to_string(), gen, kept);
        }
    }
}
/// My permissions or someone's rank moved: hands I may no longer answer go down at once.
async fn recheck_unmute_hands(qt: cxx_qt::CxxQtThread<qobject::CallController>, room_id: String, can_moderate: bool, gen: u64) {
    let ids: Vec<String> = {
        let u = unmute_asks().lock().unwrap();
        if u.gen != gen {
            return;
        }
        u.hands.keys().cloned().collect()
    };
    if ids.is_empty() {
        return;
    }
    let me = crate::session::client().and_then(|c| c.user_id().map(|u| u.to_string())).unwrap_or_default();
    let mine = crate::roles::effective_perms(&room_id, &me).await.rank;
    let mut drop = Vec::new();
    for id in ids {
        if !can_moderate || room_id.is_empty() || crate::roles::effective_perms(&room_id, &mxid_of(&id)).await.rank >= mine {
            drop.push(id);
        }
    }
    if drop.is_empty() {
        return;
    }
    {
        let mut u = unmute_asks().lock().unwrap();
        if u.gen != gen {
            return;
        }
        for id in &drop {
            u.hands.remove(id);
        }
    }
    push_unmute_hands(&qt, gen);
}

/// The async half of serverMute / serverUnmute / disconnectParticipant (and of the
/// auto re-enforcement, `announce=false`). Order per §5.4:
///   1. `disconnect` only: a packet to the TARGET alone (they must learn who removed them
///      before the SFU cuts them off — a broadcast after that never reaches them);
///   2. POST `/moderation/call` (the server verifies our token + roles and acts on the SFU);
///   3. on 2xx: broadcast the packet (so a refused request never paints a shield), and for
///      mute/unmute write / clear `dev.tinhat.call.moderation` in the call room;
///   4. `status` on success, `lastError`/`errorRev` (the server's own text) on failure.
/// Auto re-enforcement (`announce=false`) skips 3's state write — the room already says
/// muted, by the ORIGINAL moderator with the original `ts`, and that record must survive —
/// and only logs its outcome.
async fn moderate_async(
    qt: cxx_qt::CxxQtThread<qobject::CallController>,
    room_id: String,
    action: &'static str,
    target: String,
    announce: bool,
    gen: u64,
    guard: Option<String>,
) {
    let me_mxid = crate::session::client().and_then(|c| c.user_id().map(|u| u.to_string())).unwrap_or_default();
    let my_name = name_for_mxid(&me_mxid);
    let who = person_label(&target);
    // PAD-PHONE Step B: a person with more than one connection in the call (their computer + their phone's Pad) is acted
    // on as ONE person — the server covers every device and answers per device (client review #11: notices only for the
    // devices it really acted on, every failure reported)
    let person = person_devices(&target) > 1;
    if action == "disconnect" && !person {
        tinhat_streamer::publish_moderation_notice(&target, &my_name).await;
    }
    // Stage B (round 2): a toast's unmute (`guard` = the revisions it kept) is checked AGAIN right before the request
    // goes out (nothing awaited in between): the press's own check ran on the UI thread, before this task.
    if let Some(kept) = guard.as_deref() {
        let verdict = toast_verdict_now(gen != NO_CALL && asks_gen() == gen, kept, &unmute_scope(&target));
        if verdict != "act" {
            eprintln!("[moderation] toast unmute of {target} stopped before the send: {verdict}");
            let text = crate::unmuteask::stale_text(verdict, &who);
            let _ = qt.queue(move |mut o| o.as_mut().set_status(QString::from(&text)));
            return;
        }
    }
    let since = tinhat_streamer::mute_seq_now(); // (round 2) the newest revision as my request goes out
    match crate::moderation::call_action_scoped(&room_id, action, &target, person).await {
        Ok(v) => {
            let partial = person_partial_text(&v);
            let acted: Vec<String> = if person { person_ok_devices(&v) } else { vec![target.clone()] };
            // Stage B: my mutes' revisions, each as the streamer recorded it (no wait in between): the Undo's own
            let mut kept: Vec<(String, u64)> = Vec::new();
            // (round 2) a late answer that overwrote someone's newer mute (the record it replaced is newer than `since`)
            // offers no Undo (unmuteask::undo_offered)
            let mut offered = true;
            for id in &acted {
                if person && action == "disconnect" {
                    tinhat_streamer::publish_moderation_notice(id, &my_name).await;
                }
                if let Some((rev, replaced)) = tinhat_streamer::publish_moderation_packet(action, id, &my_name).await {
                    kept.push((id.clone(), rev));
                    offered &= crate::unmuteask::undo_offered(replaced, since);
                }
            }
            if action != "disconnect" && announce {
                let target_mxid = mxid_of(&target);
                if let Err(e) =
                    crate::moderation::write_mute_state(&room_id, &target_mxid, action == "mute", &me_mxid).await
                {
                    eprintln!("[moderation] state write failed ({action} {target_mxid}): {e}");
                }
            }
            if announce {
                let text = match action {
                    "mute" => format!("Muted {who} for everyone"),
                    "unmute" => format!("Unmuted {who} for everyone"),
                    _ => format!("Disconnected {who} from the call"),
                };
                // a device the server couldn't act on is reported as an error, whatever the action (review #11)
                match partial {
                    Some(p) => {
                        let text = format!("{text} — {p}");
                        let _ = qt.queue(move |mut o| o.as_mut().report_error(&text));
                    }
                    None if action == "mute" && offered => {
                        // 12.1.17: the moderator's mute toast carries an Undo (UNDO_MS) = unmute the same target,
                        // in this call only (QML checks the room)
                        let action_text = crate::unmuteask::words("muteToastAction", "");
                        // Stage B: the Undo acts only on THESE mutes (a lift + a newer mute meanwhile is never undone)
                        queue_unmute_toast(&qt, gen, true, &text, &action_text, &target, crate::unmuteask::UNDO_MS, &kept);
                        let _ = qt.queue(move |mut o| o.as_mut().set_status(QString::from(&text)));
                    }
                    None => {
                        let _ = qt.queue(move |mut o| o.as_mut().set_status(QString::from(&text)));
                    }
                }
            }
        }
        Err(e) => {
            let text = match action {
                "mute" => format!("Couldn't mute {who}: {e}"),
                "unmute" => format!("Couldn't unmute {who}: {e}"),
                _ => format!("Couldn't disconnect {who}: {e}"),
            };
            if announce {
                let _ = qt.queue(move |mut o| o.as_mut().report_error(&text));
            } else {
                eprintln!("[moderation] auto re-enforcement: {text}");
            }
        }
    }
}

/// PAD-PHONE Step B (clients round 2 #4): my person's server-vouched Pad Mic connections in the call, from the call
/// server's PUBLICATIONS (not our subscriptions): live = an unmuted mic publication, unknown = a publication list not
/// seen yet (never "stopped").
fn phone_view() -> crate::mic_handoff::Phone {
    let me = my_call_identity();
    let mut ph = crate::mic_handoff::Phone::default();
    let Some(i) = me.rfind(':').filter(|&i| i > 0) else { return ph };
    let mine = &me[..i];
    let mut ids = tinhat_streamer::call::present_participants();
    ids.sort();
    for id in ids {
        let a = chime_attrs(&id);
        if crate::persontiles::chip_of(&id, &a) != "mic" || crate::persontiles::person_of(&id, &a) != mine {
            continue;
        }
        match tinhat_streamer::call::remote_mic_live(&id) {
            Some(true) => ph.live.push(id.clone()),
            None => ph.unknown.push(id.clone()),
            Some(false) => {}
        }
        ph.present.push(id);
    }
    ph
}
fn own_pad_mics_now() -> Vec<String> {
    phone_view().live
}
/// The receiver-side mic handoff of this call (mic_handoff.rs).
fn handoff() -> &'static std::sync::Mutex<crate::mic_handoff::MicHandoff> {
    static H: std::sync::OnceLock<std::sync::Mutex<crate::mic_handoff::MicHandoff>> = std::sync::OnceLock::new();
    H.get_or_init(|| std::sync::Mutex::new(crate::mic_handoff::MicHandoff::default()))
}
/// Whether the phone holding (or last holding) the mic has a Pad session here that can hear take:false.
fn hold_has_session(h: &crate::mic_handoff::MicHandoff) -> bool {
    use crate::mic_handoff::{Hold, HoldBy};
    match &h.hold {
        Some(Hold { by: HoldBy::Pad(_), .. }) => true,
        Some(Hold { by: HoldBy::Auto(id), .. }) => {
            let base = id.rfind('~').map(|i| &id[..i]).unwrap_or(id);
            let dev = base.rsplit(':').next().unwrap_or("").to_string();
            crate::pad_ctl::node().map(|n| n.session_devices().contains(&dev)).unwrap_or(false)
        }
        None => false,
    }
}
/// do_join's muted barrier (clients round 2 #2): the mic was published muted because my phone was transmitting in the
/// roster; the in-call step then hands the mic to the handoff (or unmutes it as asked when the phone is gone by then).
static JOIN_BARRIER_MUTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// PAD-PHONE Step B: how many connections of this participant's PERSON are in the call (persontiles chime_person over
/// the call's identities: their computer + their phone's Pad connections).
fn person_devices(target: &str) -> usize {
    person_device_ids(target).len()
}
/// The identities of `target`'s person present in the call (`target`'s own devices, it included when present).
fn person_device_ids(target: &str) -> Vec<String> {
    let present = person_chimes().lock().unwrap().1.clone();
    person_ids_in(target, &present, |o| crate::persontiles::chime_person(o, &chime_attrs(o)))
}
/// [`person_device_ids`] over a given call (`present`) and person rule (the tests' seam).
fn person_ids_in(target: &str, present: &[String], person_of: impl Fn(&str) -> String) -> Vec<String> {
    let p = person_of(target);
    present.iter().filter(|o| person_of(o) == p).cloned().collect()
}
/// 12.1.17 Stage B: the current mute revisions of `ids` (the ones server-muted now) — what an Undo / ask toast keeps
/// when it is made.
fn mute_revs_of(ids: &[String]) -> Vec<(String, u64)> {
    let mut out: Vec<(String, u64)> = Vec::new();
    for id in ids {
        if out.iter().any(|(x, _)| x == id) {
            continue;
        }
        if let Some(r) = tinhat_streamer::server_mute_rev(id) {
            out.push((id.clone(), r));
        }
    }
    out
}
/// 12.1.17 Stage B: may a toast made for `revs` (its own `[[identity, revision], …]`) act now, in call `same_call`, when
/// its press would unmute `scope`? (unmuteask::toast_may_act against the streamer's revisions now: one of `scope` the
/// toast didn't keep that is muted now = a newer mute; a list that doesn't parse keeps nothing)
fn toast_verdict_now(same_call: bool, revs: &str, scope: &[String]) -> &'static str {
    toast_verdict_with(same_call, revs, scope, tinhat_streamer::server_mute_rev)
}
/// [`toast_verdict_now`] with the "revision now" lookup passed in (the tests' seam).
fn toast_verdict_with(same_call: bool, revs: &str, scope: &[String], now_rev: impl Fn(&str) -> Option<u64>) -> &'static str {
    let kept: Vec<(String, u64)> = serde_json::from_str(revs).unwrap_or_default();
    let mut pairs: Vec<(Option<u64>, Option<u64>)> = kept.iter().map(|(id, at)| (Some(*at), now_rev(id))).collect();
    for id in scope {
        if !kept.iter().any(|(k, _)| k == id) {
            pairs.push((None, now_rev(id)));
        }
    }
    crate::unmuteask::toast_may_act(same_call, &pairs)
}
/// Who an unmute of `target` reaches NOW (moderate_async: a person with more than one connection = all of them).
fn unmute_scope(target: &str) -> Vec<String> {
    let present = person_chimes().lock().unwrap().1.clone();
    unmute_scope_in(target, &present, |o| crate::persontiles::chime_person(o, &chime_attrs(o)))
}
/// [`unmute_scope`] over a given call and person rule (the tests' seam; the same rule as moderate_async's `person`).
fn unmute_scope_in(target: &str, present: &[String], person_of: impl Fn(&str) -> String) -> Vec<String> {
    let ids = person_ids_in(target, present, person_of);
    if ids.len() > 1 {
        ids
    } else {
        vec![target.to_string()]
    }
}
/// The revisions an ask's toast keeps: those of `scope` in `snapshot` (the revisions as the ask was received).
fn kept_in(snapshot: &[(String, u64)], scope: &[String]) -> Vec<(String, u64)> {
    scope.iter().filter_map(|id| snapshot.iter().find(|(k, _)| k == id).cloned()).collect()
}
/// Round 3: an ask (or a held ask's releasing mute) with the revisions of ITS moment (`snapshot`, read by the streamer):
/// Some(kept) = decide it now, keeping those of `scope`; None = the asker wasn't muted then (hold the ask / no release).
/// Never the live map: an unmute or a newer mute the app hasn't consumed yet can't decide or re-bind it.
fn ask_kept(identity: &str, snapshot: &[(String, u64)], scope: &[String]) -> Option<Vec<(String, u64)>> {
    snapshot.iter().any(|(k, _)| k == identity).then(|| kept_in(snapshot, scope))
}
/// The identities a person-wide answer acted on (`devices[]` with `result: "ok"`).
fn person_ok_devices(v: &serde_json::Value) -> Vec<String> {
    v.get("devices")
        .and_then(|d| d.as_array())
        .map(|a| {
            a.iter()
                .filter(|d| d.get("result").and_then(|r| r.as_str()) == Some("ok"))
                .filter_map(|d| d.get("identity").and_then(|i| i.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}
/// A person-wide answer with a device that failed: "1 of 2 devices didn't respond" (None = every device done).
fn person_partial_text(v: &serde_json::Value) -> Option<String> {
    let failed = v.get("failed").and_then(|x| x.as_u64()).unwrap_or(0);
    let done = v.get("done").and_then(|x| x.as_u64()).unwrap_or(0);
    (failed > 0).then(|| format!("{failed} of {} devices couldn't be reached", failed + done))
}

/// The bare mxid for a LiveKit identity (`@user:server:DEVICE` -> `@user:server`).
fn mxid_of(identity: &str) -> String {
    identity
        .rsplit_once(':')
        .map(|(m, _)| m.to_string())
        .unwrap_or_else(|| identity.to_string())
}
fn name_for(identity: &str) -> String {
    call_names()
        .lock()
        .unwrap()
        .get(&mxid_of(identity))
        .cloned()
        .unwrap_or_default()
}
/// A participant's avatar url for the tile JSON ("" when they have no photo).
pub(crate) fn avatar_for(identity: &str) -> String {
    call_avatars()
        .lock()
        .unwrap()
        .get(&mxid_of(identity))
        .cloned()
        .unwrap_or_default()
}

/// tile-avatars (2026-12-17): bumped whenever [`call_names`] / [`call_avatars`] change. The 120 ms poll
/// ([`desired_tiles_for_poll`]) re-applies names + pictures to the published tiles when it moved, so a refresh that
/// finishes after the tiles were built (the join: tiles are built at once, the pictures arrive later), a picture or name
/// changed mid-call, or a retried fetch reach every tile, the call strip under the room (liveCallParts) and the chips —
/// without waiting for an unrelated call event (it used to: initials until someone muted or joined).
static PERSONA_REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
/// One refresh at a time per process; a request while one runs is remembered (the LATEST room wins) and runs right after
/// it. Review r1: one mutex holds "running" + "pending", so the worker's "nothing left → idle" and a requester's "one
/// runs → leave it a note" can't interleave (two atomics lost the last request), and a coalesced request keeps its room.
#[derive(Default)]
struct PersonaQueue {
    running: bool,
    pending: Option<String>,
}
impl PersonaQueue {
    /// A request: remembered as the latest; true = nobody runs, the caller starts the worker.
    fn push(&mut self, room_id: &str) -> bool {
        self.pending = Some(room_id.to_string());
        !std::mem::replace(&mut self.running, true)
    }
    /// The worker's next room, or None = it goes idle in the same step (under the same lock).
    fn next(&mut self) -> Option<String> {
        let r = self.pending.take();
        if r.is_none() {
            self.running = false;
        }
        r
    }
}
fn persona_queue() -> &'static std::sync::Mutex<PersonaQueue> {
    static Q: OnceLock<std::sync::Mutex<PersonaQueue>> = OnceLock::new();
    Q.get_or_init(|| std::sync::Mutex::new(PersonaQueue::default()))
}
/// The one scheduled retry of the call's pictures (its deadline); an earlier one replaces it, a later one waits for it.
fn persona_retry_at() -> &'static std::sync::Mutex<Option<(std::time::Instant, String)>> {
    static R: OnceLock<std::sync::Mutex<Option<(std::time::Instant, String)>>> = OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(None))
}

/// Re-apply the current names + pictures to built tiles (the self tile keeps "You"; its picture is ours).
fn apply_persona(raw: &mut [serde_json::Value]) {
    for t in raw.iter_mut() {
        let Some(id) = t.get("participant").and_then(|v| v.as_str()).map(|s| s.to_string()) else { continue };
        if id == "You" {
            t["avatar"] = serde_json::Value::String(avatar_for("You"));
            continue;
        }
        t["name"] = serde_json::Value::String(name_for(&id));
        t["avatar"] = serde_json::Value::String(avatar_for(&id));
    }
}

/// Ask for a refresh of the call room's names + pictures (coalesced; off the Qt thread). Used at the join, for every
/// participant who joins, and (tile-avatars) whenever the sync shows an m.room.member change in the call room.
pub(crate) fn request_persona_refresh(room_id: &str) {
    if !persona_queue().lock().unwrap().push(room_id) {
        return;
    }
    crate::bridge::runtime().spawn(async move {
        loop {
            let Some(rid) = persona_queue().lock().unwrap().next() else { return };
            refresh_call_names(&rid).await;
        }
    });
}

/// Is a refresh for `room_id` still the one wanted? Not when the user is in another call now, or a request for another
/// room is waiting (review r1: room B's join must never get room A's per-room pictures published after it). An early
/// way out only: what is published goes through [`persona_commit`].
fn persona_still_for(room_id: &str) -> bool {
    if persona_queue().lock().unwrap().pending.as_deref().is_some_and(|p| p != room_id) {
        return false;
    }
    !active_call_room().lock().unwrap().as_deref().is_some_and(|r| r != room_id)
}

/// Publish `write` (names / pictures + PERSONA_REV) for `room_id` only while no OTHER call is active, checked and written
/// under the active-call lock so a call switch can't slip in between (review r2). Between calls (None) is allowed: the
/// next call's own join refresh rewrites every one of its people. Lock order: active call → the name/picture maps.
fn persona_commit(room_id: &str, gen: u64, write: impl FnOnce()) -> bool {
    let active = active_call_room().lock().unwrap();
    if CALL_GEN.load(std::sync::atomic::Ordering::SeqCst) != gen || active.as_deref().is_some_and(|r| r != room_id) {
        return false;
    }
    write();
    true
}

/// A refresh that found itself stale: make sure the call that IS active gets one (review r2: a stale timer or a late
/// request for the old call could take the new call's place in the queue).
fn persona_heal(room_id: &str, gen: u64) {
    let now = active_call_room().lock().unwrap().clone();
    if let Some(r) = now.filter(|r| r != room_id || CALL_GEN.load(std::sync::atomic::Ordering::SeqCst) != gen) {
        request_persona_refresh(&r);
    }
}

/// Ask for the call's pictures again in `secs` (one timer: an earlier deadline replaces a later one, another room's
/// replaces it whatever its time; review r1/r2).
fn schedule_persona_retry(room_id: &str, secs: u64) {
    let at = std::time::Instant::now() + std::time::Duration::from_secs(secs.max(1));
    {
        let mut slot = persona_retry_at().lock().unwrap();
        // an earlier deadline for the same room stays, even one already due whose task hasn't claimed it yet (review r3:
        // replacing it there left the room with no retry); every slot has a live task until it is claimed or replaced
        if slot.as_ref().is_some_and(|(cur, r)| r == room_id && *cur <= at) {
            return;
        }
        *slot = Some((at, room_id.to_string()));
    }
    let rid = room_id.to_string();
    crate::bridge::runtime().spawn(async move {
        tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await;
        {
            let mut slot = persona_retry_at().lock().unwrap();
            if slot.as_ref() != Some(&(at, rid.clone())) {
                return; // replaced
            }
            *slot = None;
        }
        if active_call_room().lock().unwrap().as_deref() == Some(rid.as_str()) {
            request_persona_refresh(&rid);
        } else {
            persona_heal(&rid, CALL_GEN.load(std::sync::atomic::Ordering::SeqCst));
        }
    });
}

/// Resolve the call room's people (names + pictures, the persona rule: their member event in this room) into
/// [`call_names`] / [`call_avatars`] (off the Qt thread). tile-avatars: names are published first, pictures as each one
/// arrives (up to 6 fetches at once; they came one after another and nothing showed until the last); a picture that is
/// gone or changed REPLACES the old entry (they were only ever inserted, so a removed picture stayed for the session);
/// a failed fetch shows initials and is retried after the persona delay (bridge::avatar_retry_in).
async fn refresh_call_names(room_id: &str) {
    use futures_util::StreamExt;
    // the call this refresh belongs to (review r3): its writes are refused once the call is left, even if rejoined
    let gen = CALL_GEN.load(std::sync::atomic::Ordering::SeqCst);
    let Some(client) = crate::session::client() else { return };
    let Ok(rid) = matrix_sdk::ruma::RoomId::parse(room_id) else { return };
    let Some(room) = client.get_room(&rid) else { return };
    refresh_call_companions(&room).await;
    // the full member list once (lazy members: someone in the call may not be in the store yet), else the store
    // a failed full fetch is tried again (review r1: a lazy-loaded caller missing from the store had no retry at all)
    let members = match room.members(matrix_sdk::RoomMemberships::ACTIVE).await {
        Ok(m) => m,
        Err(_) => {
            schedule_persona_retry(room_id, crate::persona::retry_delay_seconds(crate::persona::FailKind::Transient, 2));
            match room.members_no_sync(matrix_sdk::RoomMemberships::ACTIVE).await {
                Ok(m) => m,
                Err(_) => return,
            }
        }
    };
    if !persona_still_for(room_id) {
        persona_heal(room_id, gen);
        return;
    }
    let me = client.user_id().map(|u| u.to_string()).unwrap_or_default();
    let people: Vec<(String, crate::persona::PersonState)> = members
        .iter()
        .map(|m| {
            let st = crate::persona::PersonState {
                avatar_url: m.avatar_url().map(|u| u.to_string()),
                displayname: m.display_name().map(|n| n.to_string()),
            };
            (m.user_id().to_string(), st)
        })
        .collect();
    let named = persona_commit(room_id, gen, || {
        let mut map = call_names().lock().unwrap();
        let mut changed = false;
        for (uid, st) in &people {
            let n = crate::persona::name_for(uid, Some(st), None);
            if map.get(uid) != Some(&n) {
                map.insert(uid.clone(), n);
                changed = true;
            }
        }
        if changed {
            PERSONA_REV.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    if !named {
        persona_heal(room_id, gen);
        return;
    }
    // pictures: drop the ones that are gone at once (removed → initials now), then fetch the rest concurrently
    let mut wanted: Vec<(String, matrix_sdk::ruma::OwnedMxcUri)> = Vec::new();
    let dropped = persona_commit(room_id, gen, || {
        let mut amap = call_avatars().lock().unwrap();
        let mut changed = false;
        for (uid, st) in &people {
            let pic = crate::persona::picture_for(Some(st), None);
            if pic.is_empty() {
                changed |= amap.remove(uid).is_some();
                if *uid == me {
                    changed |= amap.remove("You").is_some();
                }
            } else {
                // picture_for only returns a valid mxc (persona::valid_picture)
                let mxc: &matrix_sdk::ruma::MxcUri = pic.as_str().into();
                wanted.push((uid.clone(), mxc.to_owned()));
            }
        }
        if changed {
            PERSONA_REV.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    });
    if !dropped {
        persona_heal(room_id, gen);
        return;
    }
    let mut retry_in: u64 = 0;
    let mut fetches = futures_util::stream::iter(wanted.into_iter().map(|(uid, mxc)| {
        let client = client.clone();
        async move {
            let url = crate::bridge::resolve_avatar(&client, &mxc).await;
            (uid, mxc, url)
        }
    }))
    .buffer_unordered(6);
    while let Some((uid, mxc, url)) = fetches.next().await {
        if !persona_still_for(room_id) {
            persona_heal(room_id, gen);
            return; // another call / room now: its own refresh publishes
        }
        let mut wait_for: u64 = 0;
        let published = persona_commit(room_id, gen, || {
        let mut amap = call_avatars().lock().unwrap();
        let changed = match url {
            Some(u) => {
                let c = amap.get(&uid) != Some(&u);
                if uid == me {
                    amap.insert("You".to_string(), u.clone());
                }
                amap.insert(uid, u);
                c
            }
            None => {
                // failed (or waiting for its retry time): initials, never the previous person's old picture
                wait_for = crate::bridge::avatar_retry_in(mxc.as_str()).max(1);
                let c = amap.remove(&uid).is_some();
                if uid == me {
                    amap.remove("You");
                }
                c
            }
        };
        if changed {
            PERSONA_REV.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        });
        if !published {
            persona_heal(room_id, gen);
            return;
        }
        if wait_for > 0 {
            retry_in = if retry_in == 0 { wait_for } else { retry_in.min(wait_for) };
        }
    }
    if retry_in > 0 {
        schedule_persona_retry(room_id, retry_in);
    }
}

/// Is this LiveKit identity (`@user:server:DEVICE`) the Memories recorder the user's server announces? 0.8.8: its
/// presence drives the 🔴 REC indicator instead of a participant tile (a deliberate choice: it is not shown as another
/// user). With no recorder announced nothing is one (room.rs recorder_mxid).
pub(crate) fn recorder_identity(identity: &str, recorder: Option<&str>) -> bool {
    recorder.is_some_and(|r| crate::server_offer::is_recorder_id(identity, r))
}
fn is_vod_bot(identity: &str) -> bool {
    recorder_identity(identity, crate::room::recorder_mxid().as_deref())
}

/// Build the enriched tiles JSON the QML grid consumes:
///   `[{id, participant, kind:"video"|"screenshare"|"avatar", name, screenshare, muted, avatar}]`
/// — video/screenshare tiles from subscribed tracks PLUS an avatar tile for every connected
/// participant who has no camera tile (so voice-only / camera-off peers still appear), PLUS
/// the self-view when active. `name` is the resolved display name ("" => QML localpart fallback).
fn tiles_json_enriched(
    tiles: &[(String, String, bool)],
    participants: &std::collections::HashSet<String>,
    muted: &std::collections::HashSet<String>,
) -> String {
    build_tiles(tiles, participants, muted).json
}

/// [`tiles_json_enriched`] with what the poll needs to fold the tiles again (publish with `publish_desired`).
fn build_tiles(
    tiles: &[(String, String, bool)],
    participants: &std::collections::HashSet<String>,
    muted: &std::collections::HashSet<String>,
) -> BuiltTiles {
    use std::sync::atomic::Ordering;
    let persona_at_build = PERSONA_REV.load(Ordering::SeqCst);
    let mut arr: Vec<serde_json::Value> = Vec::new();
    if selfview_active().load(Ordering::Relaxed) {
        let (sm, sm_by) = server_mute_fields(&my_call_identity());
        arr.push(serde_json::json!({
            "id": SELFVIEW_ID, "participant": "You", "kind": "video",
            "name": "You", "screenshare": false, "muted": false,
            "avatar": avatar_for("You"),
            "serverMuted": sm, "serverMutedBy": sm_by,
        }));
    }
    // 12.1.3: a MUTED camera is drawn as the avatar, never as its last frame. The camera tile STAYS in the model
    // with `cameraMuted` (the tile paints the avatar over its video surface): dropping the row destroyed the delegate
    // while its qml6glsink was still bound (VideoRemoved's predetach order exists to avoid exactly that crash).
    let muted_cams = muted_cameras().lock().unwrap().clone();
    // identities that already have a CAMERA (non-screenshare) tile — no avatar tile for them.
    let cam: std::collections::HashSet<&String> = tiles
        .iter()
        .filter(|(_, _, ss)| !ss)
        .map(|(_, id, _)| id)
        .collect();
    for (id, identity, ss) in tiles {
        let (rec_only, tuned_in) = tinhat_streamer::tile_recording_state(id);
        let (sm, sm_by) = server_mute_fields(identity);
        arr.push(serde_json::json!({
            "id": id, "participant": identity,
            "kind": if *ss { "screenshare" } else { "video" },
            "name": name_for(identity), "screenshare": ss,
            "muted": muted.contains(identity),
            "avatar": avatar_for(identity),
            "recordingOnly": rec_only, "tunedIn": tuned_in,
            "serverMuted": sm, "serverMutedBy": sm_by,
            "cameraMuted": !ss && muted_cams.contains(identity),
        }));
    }
    for identity in participants {
        if !cam.contains(identity) {
            let (sm, sm_by) = server_mute_fields(identity);
            arr.push(serde_json::json!({
                "id": format!("avatar_{identity}"), "participant": identity,
                "kind": "avatar", "name": name_for(identity),
                "screenshare": false, "muted": muted.contains(identity),
                "avatar": avatar_for(identity),
                "serverMuted": sm, "serverMutedBy": sm_by,
            }));
        }
    }
    // Screen share P3: a phone's share-only companion joins its person's tiles (no second avatar / name). The unfolded
    // tiles + the pairs' revision go with the JSON to set_desired_tiles, so the poll can fold them again.
    let (rev, pairs) = current_companion_pairs();
    let rev = fold_rev(rev);
    let folded = fold_all(arr.clone(), &pairs);
    let json = serde_json::to_string(&folded).unwrap_or_else(|_| "[]".to_string());
    // the PERSONA_REV read AFTER the names/pictures above were taken would hide a change made in between: read it first
    BuiltTiles { json, raw: arr, rev, persona: persona_at_build }
}

/// Headless gate for QOL Phase 1.5.0 — proves a participant's real profile picture
/// reaches the call tiles, which is the thing that was silently missing:
///   TINHAT_CALLAVATAR=1 TINHAT_USER=… TINHAT_PASS=… ./tinhat
///
/// Sets a real avatar on a scratch account, creates a room, runs the SAME
/// `refresh_call_names` the call uses, and asserts the tile JSON carries a usable
/// avatar for that participant. Exits 0/1.
pub async fn headless_avatar_test() -> bool {
    let mut fails = 0;
    let mut check = |label: &str, ok: bool| {
        eprintln!("[callavatar] {} {label}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            fails += 1;
        }
    };

    let (Ok(user), Ok(pass)) = (std::env::var("TINHAT_USER"), std::env::var("TINHAT_PASS")) else {
        eprintln!("[callavatar] FAIL: need TINHAT_USER + TINHAT_PASS");
        return false;
    };
    let hs = match crate::bridge::env_homeserver() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("[callavatar] FAIL: {e}");
            return false;
        }
    };
    let client = match crate::bridge::headless_login(&hs, &user, &pass).await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[callavatar] FAIL: login: {e}");
            return false;
        }
    };
    crate::session::set_client(client.clone());

    // A 1x1 PNG is enough: we are testing the RESOLUTION PATH, not image decoding.
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F,
        0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49,
        0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let mime: mime::Mime = "image/png".parse().unwrap();
    match client.account().upload_avatar(&mime, PNG.to_vec()).await {
        Ok(_) => check("avatar uploaded + set on the account", true),
        Err(e) => check(&format!("avatar upload ({e})"), false),
    }

    use matrix_sdk::ruma::api::client::room::create_room;
    let room = match client.create_room(create_room::v3::Request::new()).await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[callavatar] FAIL: create room: {e}");
            return false;
        }
    };
    let room_id = room.room_id().to_string();

    // refresh_call_names reads the LOCAL store (members_no_sync) — in the running app the
    // background sync has always filled it, but a headless run has synced nothing, so the
    // member list is empty and every avatar resolves to "". Sync first, exactly like the
    // app does, or this gate measures the harness instead of the feature.
    let sync_settings =
        crate::bridge::sync_settings().timeout(std::time::Duration::from_secs(5));
    let mut resolved = false;
    for i in 0..10 {
        if let Err(e) = client.sync_once(sync_settings.clone()).await {
            eprintln!("[callavatar] sync_once: {e}");
        }
        refresh_call_names(&room_id).await;
        if !avatar_for("You").is_empty() {
            eprintln!("[callavatar] resolved after {} sync pass(es)", i + 1);
            resolved = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    check("resolves within a few sync passes", resolved);

    let me = client.user_id().map(|u| u.to_string()).unwrap_or_default();
    let identity = format!("{me}:TESTDEVICE");
    let by_identity = avatar_for(&identity);
    check("avatar resolves for a LiveKit identity", !by_identity.is_empty());
    check("self-view ('You') resolves too", !avatar_for("You").is_empty());

    // The resolved url must be a file that actually exists — an empty or dangling path
    // renders as the placeholder, which is the bug we are fixing.
    let path = crate::platform::path_from_file_url(&by_identity);
    check(
        "resolved avatar file exists on disk",
        !path.is_empty() && std::path::Path::new(&path).exists(),
    );

    // And it must survive into the JSON the QML grid actually binds to.
    let mut participants = std::collections::HashSet::new();
    participants.insert(identity.clone());
    let json = tiles_json_enriched(&[], &participants, &std::collections::HashSet::new());
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap_or_default();
    let tile_avatar = parsed
        .as_array()
        .and_then(|a| a.iter().find(|t| t["kind"] == "avatar"))
        .and_then(|t| t["avatar"].as_str())
        .unwrap_or("");
    check("call-tile JSON carries the avatar", !tile_avatar.is_empty());

    let _ = room.leave().await;
    eprintln!("[callavatar] VERDICT: {}", if fails == 0 { "PASS" } else { "FAIL" });
    fails == 0
}

/// Our media keys for the active call (calls round M2): the key in use, the minted one waiting for its use time,
/// the rotate-on-leave planner and the call-server departures it reads. `gen` = the join generation that minted
/// them: the identity of the call — the loops that announce keys stop when it changes, not when a key changes
/// (rotation swaps keys inside one call). Set in `do_join`, cleared on leave / exit / teardown.
struct CallKeys {
    gen: u64,
    room: String,
    cur: ([u8; 16], u8),
    pending: Option<([u8; 16], u8)>,
    planner: crate::callrules::Planner,
    sfu_gone: crate::callrules::SfuGone,
    /// per-identity counter of SFU joins / leaves, so a leave's (async) session lookup never lands after a later join
    sfu_epoch: std::collections::HashMap<String, u64>,
    /// our own SFU room is connected: SFU departures are only recorded then
    connected: bool,
    /// a member-list load is running for unknown members (once at a time)
    loading_members: bool,
    /// `cur` changed and the streamer hasn't confirmed encrypting with it yet (the driver retries)
    switch_owed: bool,
    /// per device, the newest key index whose send failed and is still owed (resent on the ladder)
    resend: crate::callrules::ResendBook,
}

impl CallKeys {
    /// What every ladder / steady / refresh / resume announce sends: current first, then the pending key.
    fn announce_keys(&self) -> Vec<([u8; 16], u8)> {
        let mut v = vec![self.cur];
        v.extend(self.pending);
        v
    }
    fn key_at(&self, index: u8) -> Option<([u8; 16], u8)> {
        if self.cur.1 == index {
            return Some(self.cur);
        }
        self.pending.filter(|p| p.1 == index)
    }
}

fn call_keys() -> &'static std::sync::Mutex<Option<CallKeys>> {
    static K: OnceLock<std::sync::Mutex<Option<CallKeys>>> = OnceLock::new();
    K.get_or_init(|| std::sync::Mutex::new(None))
}

/// Wakes the rotation driver (a membership / member / device-list change, an SFU join or leave, our reconnect).
fn rotation_wake() -> &'static tokio::sync::Notify {
    static N: OnceLock<tokio::sync::Notify> = OnceLock::new();
    N.get_or_init(tokio::sync::Notify::new)
}

/// The keys of the current call (`gen`, the announce list); None outside a call.
fn current_keys() -> Option<(u64, Vec<([u8; 16], u8)>)> {
    call_keys().lock().unwrap().as_ref().map(|k| (k.gen, k.announce_keys()))
}

/// The sync loop saw a change that can move the key recipients of `room_id` (an `m.call.member` / `m.room.member`
/// state event there, or a device-list change of anyone): let the rotation driver look now instead of at its tick.
pub(crate) fn rotation_poke(room_id: Option<&str>) {
    let ours = call_keys().lock().unwrap().as_ref().map(|k| room_id.map(|r| r == k.room).unwrap_or(true)).unwrap_or(false);
    if ours {
        rotation_wake().notify_one();
    }
}

/// The sync response touched the key recipients of our call: a call-member or room-member state change in the call
/// room. (Device-list changes come through the crypto store's devices stream, see `rotation_driver`.) (Called from the sync loop: add_event_handler doesn't dispatch under sync_once.)
pub(crate) fn rotation_on_sync(response: &matrix_sdk::sync::SyncResponse) {
    let Some(room) = call_keys().lock().unwrap().as_ref().map(|k| k.room.clone()) else { return };
    let Ok(rid) = matrix_sdk::ruma::RoomId::parse(room.as_str()) else { return };
    let Some(up) = response.rooms.joined.get(&rid) else { return };
    use matrix_sdk::sync::State;
    let hit = |ty: Option<String>| matches!(ty.as_deref(), Some(crate::rtc::MEMBER_EVENT_TYPE) | Some("m.room.member"));
    let state = match &up.state {
        State::Before(e) | State::After(e) => e,
    };
    let touched = state.iter().any(|r| hit(r.get_field::<String>("type").ok().flatten()))
        || up.timeline.events.iter().any(|ev| {
            ev.raw().get_field::<String>("state_key").ok().flatten().is_some() && hit(ev.raw().get_field::<String>("type").ok().flatten())
        });
    if touched {
        rotation_poke(Some(&room));
        // tile-avatars: someone's picture or name may have changed (a global profile change arrives as a new member
        // event in every room): the tiles, the call strip and the chips follow without anyone leaving the call
        request_persona_refresh(room.as_str());
    }
}

/// An SFU participant left (`left`) or joined our call room: keep the call-server departures (DESIGN §3.1) — only
/// while our own room is connected — and wake the driver. Identities that aren't `@user:server:DEVICE` (hashed
/// MSC4143 ones) are ignored. A leave looks the session's `created_ts` up in the store first (async); a join of the
/// same identity meanwhile wins (epoch).
fn rotation_sfu_event(room_id: &str, identity: &str, left: bool) {
    let (epoch, gen) = {
        let mut g = call_keys().lock().unwrap();
        let Some(k) = g.as_mut().filter(|k| k.room == room_id && k.connected) else { return };
        let gen = k.gen;
        let e = k.sfu_epoch.entry(identity.to_string()).or_insert(0);
        *e += 1;
        let epoch = *e;
        if !left {
            k.sfu_gone.joined(identity);
        }
        (epoch, gen)
    };
    if !left {
        rotation_wake().notify_one();
        return;
    }
    let (rid, id) = (room_id.to_string(), identity.to_string());
    crate::bridge::runtime().spawn(async move {
        let Some(client) = crate::session::client() else { return };
        let Some(room) = matrix_sdk::ruma::RoomId::parse(rid.as_str()).ok().and_then(|r| client.get_room(&r)) else { return };
        let sessions = crate::rtc::live_sessions(&room).await;
        {
            let mut g = call_keys().lock().unwrap();
            let Some(k) = g.as_mut().filter(|k| k.gen == gen && k.connected) else { return };
            if k.sfu_epoch.get(&id) != Some(&epoch) {
                return; // joined again meanwhile
            }
            k.sfu_gone.left(&id, &sessions);
        }
        rotation_wake().notify_one();
    });
}

/// Our own SFU connection came (back): SFU departures start over (no false departures after a reconnect); while it
/// is down, SFU joins / leaves aren't recorded.
fn rotation_connected(room_id: &str, connected: bool) {
    {
        let mut g = call_keys().lock().unwrap();
        let Some(k) = g.as_mut().filter(|k| k.room == room_id) else { return };
        k.connected = connected;
        if connected {
            k.sfu_gone.clear();
            k.sfu_epoch.clear();
        }
    }
    if connected {
        rotation_wake().notify_one();
    }
}

fn sfu_gone_now() -> Vec<(String, u64)> {
    call_keys().lock().unwrap().as_ref().map(|k| k.sfu_gone.entries().to_vec()).unwrap_or_default()
}

/// Send our media keys (`keys`: each its own `io.element.call.encryption_keys` event, current first — never an
/// array) over ENCRYPTED to-device to the devices the recipient rule allows right now (`only`: further limited to
/// these `user|device` ids — the planner's newcomers / a mint's recipients). Reports the ids that got every key and
/// the ones whose send failed.
///
/// Recipient rule v2 (calls round, DESIGN §3.1; [`crate::rtc::key_recipients_now`]): the web's rule (live,
/// well-formed membership; the user JOINED to the room; not this device) + the device still exists + it hasn't left
/// the call server in this session. Every key send goes through here: join, the planner's newcomer / mint sends,
/// ladder rungs, the 60 s steady loop, the membership refresh, the screen share.
///
/// The send boundary (12.0.5 review item 1): the devices are resolved first (that may wait on a key query), then
/// each device is its own batch and the rule is re-read from the store right before that batch is dispatched
/// ([`crate::callrules::dispatch_checked`]) — one batch per device AND key, so the pending key is checked again after
/// the current one went out — and a leave / kick that syncs while earlier batches (and their retries) are in flight
/// drops the later ones. What remains: the SDK's one-time-key claim and the one HTTP request of that
/// batch run after its check (matrix-sdk 0.18 can't split them off); a leave that lands inside that window is
/// covered by the rotation, which re-keys everyone else ~6 s later.
///
/// Unknown members (lazy-loaded member list, 12.0.5 review item 3): they get nothing now and never hold up the
/// known peers; the member list loads in the background and the rotation driver keys them as newcomers.
pub(crate) async fn announce_key_to_members(
    client: &matrix_sdk::Client,
    room: &matrix_sdk::Room,
    user_id: &str,
    device_id: &str,
    keys: &[([u8; 16], u8)],
    only: Option<&[String]>,
    call_gen: Option<u64>,
) -> AnnounceReport {
    if keys.is_empty() {
        return AnnounceReport { sent: vec![], failed: vec![] };
    }
    if keys_receive_only() {
        eprintln!("[e2ee] not announcing: watching, receive-only");
        return AnnounceReport { sent: vec![], failed: vec![] };
    }
    let our_member_id = format!("{user_id}:{device_id}");
    // the call these keys belong to (the caller's generation, else the current one, fixed BEFORE any await): a send
    // that outlives its call stops
    let gen_at_start = call_gen.or_else(|| current_keys().map(|(g, _)| g));
    let r = crate::rtc::key_recipients_now(room, user_id, device_id, &sfu_gone_now()).await;
    if r.unknown_members {
        load_members_then_wake(room);
    }
    if r.retry_soon {
        wake_in(std::time::Duration::from_secs(2));
    }
    let mut unresolved: Vec<String> = Vec::new();
    let idx_all: Vec<u8> = keys.iter().map(|k| k.1).collect();
    if r.retry_soon {
        // planner recipients a failed / moved store read left out this round still owe these keys (Astra round 4)
        if let (Some(o), Some(k)) = (only, call_keys().lock().unwrap().as_mut().filter(|k| Some(k.gen) == gen_at_start)) {
            for id in o.iter().filter(|id| !r.ids.contains(id)) {
                for i in &idx_all {
                    k.resend.failed(id, *i);
                }
            }
        }
    }
    let ids: Vec<String> = r.ids.into_iter().filter(|id| only.map(|o| o.contains(id)).unwrap_or(true)).collect();
    let mut targets: Vec<(String, matrix_sdk::encryption::identities::Device)> = Vec::new();
    for id in &ids {
        let Some((peer_user, peer_dev)) = id.split_once('|') else { continue };
        if let Ok(uid) = matrix_sdk::ruma::UserId::parse(peer_user) {
            let did = matrix_sdk::ruma::OwnedDeviceId::from(peer_dev);
            let mut dev = client.encryption().get_device(&uid, &did).await.ok().flatten();
            if dev.is_none() {
                // The device isn't in our local crypto store yet (e.g. a phone we haven't
                // key-queried this session) — get_device reads the local store only. Force a
                // keys_query for this user, then retry ONCE. Without this the peer is silently
                // dropped and never receives our key, so our audio/video stays silent/black to
                // them. Best-effort; the returned identity is ignored.
                let _ = client.encryption().request_user_identity(&uid).await;
                dev = client.encryption().get_device(&uid, &did).await.ok().flatten();
                if dev.is_none() {
                    eprintln!("[send-key-td] device {peer_user}/{peer_dev} unresolved after key-query — skipping");
                    unresolved.push(id.clone());
                }
            }
            if let Some(dev) = dev {
                targets.push((id.clone(), dev));
            }
        }
    }
    let rid = room.room_id().to_owned();
    let idx: Vec<u8> = keys.iter().map(|k| k.1).collect();
    // the web's noteHolders: everyone this send may reach holds the keys from now on — BEFORE the send, so a device
    // that gets the key and leaves before the next look still rotates it
    if let Some(k) = call_keys().lock().unwrap().as_mut().filter(|k| Some(k.gen) == gen_at_start) {
        let ids: Vec<String> = targets.iter().map(|(id, _)| id.clone()).collect();
        k.planner.note_holders(&ids, &idx);
    }
    let transient: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let transient_ref = &transient;
    // one batch per (device, key), current key first: each re-checked right before its own send
    let batches: Vec<(String, matrix_sdk::encryption::identities::Device, ([u8; 16], u8))> =
        targets.iter().flat_map(|(id, dev)| keys.iter().map(move |k| (id.clone(), dev.clone(), *k))).collect();
    let rep = crate::callrules::dispatch_checked(
        batches,
        |(id, _, (_, idx))| format!("{id}#{idx}"),
        |tag| async move {
            let id = tag.rsplit_once('#').map(|(i, _)| i.to_string()).unwrap_or_default();
            let now = crate::rtc::key_recipients_now(room, user_id, device_id, &sfu_gone_now()).await;
            // checked AFTER the read: the call this send belongs to must still be the current one, and this device not
            // watching (the receive-only rule at the send boundary, Astra r3 #3)
            if current_keys().map(|(g, _)| g) != gen_at_start || keys_receive_only() {
                return false;
            }
            if now.ids.contains(&id) {
                return true;
            }
            if now.retry_soon {
                transient_ref.lock().unwrap().push(tag); // a store read failed: retryable, not a leave
            }
            false
        },
        |(_, dev, (key, index))| {
            let (rid, member) = (rid.clone(), our_member_id.clone());
            async move {
                if keys_receive_only() {
                    return false; // watching since this batch was checked: nothing goes out
                }
                match crate::e2ee_keys::send_our_key_to_device(client, &rid, device_id, &member, &key, index, std::slice::from_ref(&dev)).await {
                    Ok(failed) => failed.is_empty(),
                    Err(e) => {
                        eprintln!("[send-key-td] to-device key #{index} to {}/{} failed: {e}", dev.user_id(), dev.device_id());
                        false
                    }
                }
            }
        },
    )
    .await;
    let id_of = |tag: &String| tag.rsplit_once('#').map(|(i, _)| i.to_string()).unwrap_or_default();
    // a device counts as keyed only when every key reached it
    let mut sent: Vec<String> = Vec::new();
    for (id, _) in &targets {
        let all = idx.iter().all(|i| rep.sent.contains(&format!("{id}#{i}")));
        if all && !sent.contains(id) {
            sent.push(id.clone());
        }
    }
    let transient = transient.into_inner().unwrap();
    // resend obligations, per index: a failed batch owes that key; a delivered one clears only that index or older
    if let Some(k) = call_keys().lock().unwrap().as_mut().filter(|k| Some(k.gen) == gen_at_start) {
        for tag in &rep.sent {
            if let Some((id, i)) = tag.rsplit_once('#').and_then(|(id, i)| i.parse::<u8>().ok().map(|i| (id, i))) {
                k.resend.delivered(id, i);
            }
        }
        for tag in rep.failed.iter().chain(transient.iter()) {
            if let Some((id, i)) = tag.rsplit_once('#').and_then(|(id, i)| i.parse::<u8>().ok().map(|i| (id, i))) {
                k.resend.failed(id, i);
            }
        }
        for id in &unresolved {
            for i in &idx {
                k.resend.failed(id, *i);
            }
        }
    }
    let mut dropped: Vec<String> = rep.dropped.iter().filter(|t| !transient.contains(t)).map(id_of).collect();
    dropped.dedup();
    let mut failed: Vec<String> = rep.failed.iter().chain(transient.iter()).map(id_of).collect();
    failed.extend(unresolved);
    failed.sort();
    failed.dedup();
    if !dropped.is_empty() {
        eprintln!("[send-key-td] {} recipient(s) left before their send — not sent", dropped.len());
    }
    if failed.is_empty() {
        eprintln!("[send-key-td] announced media key {idx:?} to {} device(s) over to-device", sent.len());
    } else {
        eprintln!("[send-key-td] announced {idx:?} to {} device(s), {} FAILED: {failed:?}", sent.len(), failed.len());
    }
    AnnounceReport { sent, failed }
}

/// What an announce did: devices that got every key / devices with a failed send (not the ones that left).
pub(crate) struct AnnounceReport {
    pub sent: Vec<String>,
    pub failed: Vec<String>,
}

/// Load the call room's member list once in the background (a peer whose `m.room.member` lazy loading never sent us
/// gets no key until we know they joined), then wake the rotation driver: its step keys them as newcomers.
fn load_members_then_wake(room: &matrix_sdk::Room) {
    {
        let mut g = call_keys().lock().unwrap();
        let Some(k) = g.as_mut().filter(|k| k.room == room.room_id().as_str() && !k.loading_members) else { return };
        k.loading_members = true;
    }
    let room = room.clone();
    crate::bridge::runtime().spawn(async move {
        let loaded = crate::rtc::load_members(&room).await;
        if let Some(k) = call_keys().lock().unwrap().as_mut().filter(|k| k.room == room.room_id().as_str()) {
            k.loading_members = false;
        }
        if loaded {
            eprintln!("[send-key-td] member list loaded — keying members that were unknown");
            rotation_wake().notify_one();
        }
    });
}

/// Re-announce our media keys to ALL current call-member devices, triggered when a peer
/// joins the SFU — essential when the peer joins AFTER us (the initial members-announce in
/// `do_join` couldn't reach a peer that wasn't there yet). We re-announce to EVERYONE
/// rather than invert the LiveKit identity, because that identity may be the colon form
/// (`userId:deviceId`) OR a hashed MSC4143/RTC form — re-sending to already-keyed peers is
/// harmless, and the member enumeration is the format-agnostic source of truth. `identity`
/// is used only for the log line.
async fn announce_key_to_peer(room_id: String, identity: String) {
    let Some(client) = crate::session::client() else { return };
    let Ok(rid) = matrix_sdk::ruma::RoomId::parse(&room_id) else { return };
    let Some(room) = client.get_room(&rid) else { return };
    let Some((gen, _)) = current_keys() else { return };
    let our_device = client.device_id().map(|d| d.to_string()).unwrap_or_default();
    let our_user = client.user_id().map(|u| u.to_string()).unwrap_or_default();
    eprintln!("[send-key-td] peer {identity} joined — re-announcing key to call members");
    // Re-announce LADDER: the peer's LiveKit join routinely BEATS their m.call.member
    // state syncing to us, in which case the enumeration inside announce_key_to_members
    // silently misses them and nothing re-sends until the 60s steady re-announce loop
    // catches up — our audio/video stays static/black for that peer the whole time.
    // A few spaced re-sends cover the sync lag; re-keying already-keyed peers is
    // harmless (byte-identical key, receivers overwrite).
    for (i, delay_s) in [0u64, 3, 10, 30, 60, 120].into_iter().enumerate() {
        if delay_s > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(delay_s)).await;
        }
        // Stop if the call ended or another join owns the keys (calls round: keyed on the join generation — a
        // rotation swaps the key inside the same call and the ladder must keep going, with the keys read afresh).
        if active_call_room().lock().unwrap().as_deref() != Some(room_id.as_str()) {
            return;
        }
        let Some((g, keys)) = current_keys() else { return };
        if g != gen {
            return;
        }
        if i > 0 {
            eprintln!("[send-key-td] re-announce #{i} for {identity} (membership sync-lag cover)");
        }
        announce_key_to_members(&client, &room, &our_user, &our_device, &keys, None, Some(gen)).await;
        // (The one-shot room-event mirror that used to follow the first rung was retired
        // on 2026-09-21 — see do_join. To-device is the whole transport.)
    }
}

/// The rotate-on-leave driver of one call (calls round M2, DESIGN §3.2–§3.5): looks at the recipient set R on every
/// wake-up (membership / member / device-list change, SFU join or leave, our reconnect) and on a tick (1 s while a
/// departure or a pending key exists, else 5 s), runs the planner and carries out its actions: newcomers get every
/// key they need, a debounced departure mints index+1 for the rest, and that key goes into use 3 s later. Ends
/// with the call (join generation). The server's kill switch (`call_key_rotation: false`) stops the minting.
async fn rotation_driver(room: matrix_sdk::Room, my_gen: u64) {
    let rid = room.room_id().to_string();
    let Some(client) = crate::session::client() else { return };
    let user = client.user_id().map(|u| u.to_string()).unwrap_or_default();
    let device = client.device_id().map(|d| d.to_string()).unwrap_or_default();
    let mut prev: Vec<String> = Vec::new();
    let mut departed: Vec<String> = Vec::new();
    // a removed / logged-out device of a holder: the crypto store's device updates wake us (ended with the driver)
    struct AbortOnDrop(tokio::task::JoinHandle<()>);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _devices = AbortOnDrop({
        let c = client.clone();
        crate::bridge::runtime().spawn(async move {
            use futures_util::StreamExt;
            let Ok(stream) = c.encryption().devices_stream().await else { return };
            let mut stream = std::pin::pin!(stream);
            while let Some(up) = stream.next().await {
                let users: Vec<String> = up.new.keys().chain(up.changed.keys()).map(|u| u.to_string()).collect();
                crate::rtc::bump_device_revs(&users);
                rotation_wake().notify_one();
            }
        })
    });
    // the due time the last immediate (0 ms) wake was for: still overdue at the next look → back to the tick's pace
    let mut overdue_seen: Option<u64> = None;
    loop {
        let tick = match call_keys().lock().unwrap().as_ref() {
            // sleep to the planner's next due time (debounce end / use), the 1 s / 5 s tick as the fallback
            Some(k) if k.gen == my_gen => {
                if k.switch_owed {
                    1000
                } else {
                    let now = crate::rtc::now_ms_pub();
                    let due = [k.planner.use_at(), k.planner.mint_at()].into_iter().flatten().min();
                    match due {
                        Some(at) if at <= now && overdue_seen == Some(at) => k.planner.next_tick_ms(),
                        Some(at) if at <= now => {
                            overdue_seen = Some(at);
                            0
                        }
                        _ => k.planner.next_wake_ms(now),
                    }
                }
            }
            _ => return,
        };
        tokio::select! {
            _ = rotation_wake().notified() => {}
            _ = tokio::time::sleep(std::time::Duration::from_millis(tick)) => {}
        }
        if join_gen_stale(my_gen) || active_call_room().lock().unwrap().as_deref() != Some(rid.as_str()) {
            return;
        }
        refresh_call_companions(&room).await; // a membership change may fold / unfold a phone's share (P3)
        // the switch first: never behind the recipient read below (the mint's own timer normally fires it)
        if !use_due(my_gen, &client, &room, &user, &device).await {
            return;
        }
        let r = crate::rtc::key_recipients_now(&room, &user, &device, &sfu_gone_now()).await;
        if r.unknown_members {
            load_members_then_wake(&room);
        }
        if r.retry_soon {
            wake_in(std::time::Duration::from_secs(2));
        }
        for id in prev.iter().filter(|p| !r.ids.contains(p)) {
            eprintln!("[key-rotate] {id} no longer a key recipient");
            if !departed.contains(id) {
                departed.push(id.clone());
            }
        }
        prev = r.ids.clone();
        let rotate = !crate::server_offer::current().key_rotation_off;
        // the planner's step, the mint's key and the switch's promotion happen under ONE lock (Astra round 4): no
        // timer tick or second step can slip between "the planner moved" and "our keys follow it"
        let work = {
            let mut g = call_keys().lock().unwrap();
            let Some(k) = g.as_mut().filter(|k| k.gen == my_gen) else { return };
            k.planner.set_rotation(rotate);
            let acts = k.planner.step(crate::rtc::now_ms_pub(), &r.ids);
            let mut work: Vec<Work> = Vec::new();
            for a in acts {
                match a {
                    crate::callrules::Action::Announce { keys, to } => {
                        let ks: Vec<([u8; 16], u8)> = keys.iter().filter_map(|i| k.key_at(*i)).collect();
                        work.push(Work::Newcomers(ks, to));
                    }
                    crate::callrules::Action::Mint { index, to } => {
                        let persisted = crate::e2ee_keys::advance_persisted_key_index();
                        if persisted != index {
                            eprintln!("[key-rotate] persisted counter gave #{persisted}, the planner #{index} — using #{index}");
                        }
                        let (key, _) = crate::e2ee_keys::make_sender_key();
                        k.pending = Some((key, index));
                        let use_in = k.planner.use_at().unwrap_or(0).saturating_sub(crate::rtc::now_ms_pub());
                        work.push(Work::Mint((key, index), to, use_in));
                    }
                    crate::callrules::Action::Use(index) => {
                        if let Some(rec) = promote_locked(k, index) {
                            work.push(Work::Recovered(rec));
                        }
                    }
                }
            }
            work
        };
        for w in work {
            match w {
                Work::Newcomers(ks, to) => {
                    // newcomers: sent off the driver's path, so a slow send never holds up a mint or a switch
                    eprintln!("[key-rotate] newcomer(s) {to:?} get {:?}", ks.iter().map(|k| k.1).collect::<Vec<_>>());
                    let (c, rm, u, d) = (client.clone(), room.clone(), user.clone(), device.clone());
                    crate::bridge::runtime().spawn(async move {
                        let rep = announce_key_to_members(&c, &rm, &u, &d, &ks, Some(&to), Some(my_gen)).await;
                        // assembly-037 D2: a newcomer the announce's recipient read left out (retry_soon) is owed the
                        // keys but isn't in rep.failed: arm the ladder whenever anything is owed, not only on a failure
                        let owed = call_keys().lock().unwrap().as_ref().filter(|k| k.gen == my_gen).is_some_and(|k| !k.resend.to().is_empty());
                        if !rep.failed.is_empty() || owed {
                            schedule_resends(&c, &rm, &u, &d, my_gen, tokio::time::Instant::now());
                        }
                    });
                }
                Work::Mint((key, index), to, use_in) => {
                    eprintln!("[key-rotate] mint #{index} → {} device(s) (left: {})", to.len(), if departed.is_empty() { "—".to_string() } else { departed.join(", ") });
                    departed.clear();
                    // the switch has its own timer (the web's Planner.tick): it fires at use time whatever the driver
                    // and the sends are doing
                    let use_at = tokio::time::Instant::now() + std::time::Duration::from_millis(use_in);
                    {
                        let (c, rm, u, d) = (client.clone(), room.clone(), user.clone(), device.clone());
                        crate::bridge::runtime().spawn(async move {
                            tokio::time::sleep_until(use_at).await;
                            use_due(my_gen, &c, &rm, &u, &d).await;
                        });
                    }
                    if !to.is_empty() {
                        // awaited at most 2.5 s (the web's rule); the send itself carries on, and its failures go to
                        // the resend ladder anchored at the switch
                        let (c, rm, u, d) = (client.clone(), room.clone(), user.clone(), device.clone());
                        let send = crate::bridge::runtime().spawn(async move {
                            announce_key_to_members(&c, &rm, &u, &d, &[(key, index)], Some(&to), Some(my_gen)).await;
                            schedule_resends(&c, &rm, &u, &d, my_gen, use_at);
                        });
                        if tokio::time::timeout(std::time::Duration::from_millis(2500), send).await.is_err() {
                            eprintln!("[key-rotate] mint #{index}: the send is still running after 2.5 s — not waiting for it");
                        }
                    }
                }
                Work::Recovered(rec) => send_recovered(my_gen, rec, &client, &room, &user, &device),
            }
        }
        // a switch that didn't take: retried every tick until the streamer confirms it (never silently left on the old key)
        if !switch_sender(my_gen).await {
            return;
        }
    }
}

/// Make the streamer encrypt with the key in use when a switch is owed. False = this call is over (stop the driver).
/// Residual (as on the web): a failed SENDER install is retried every 1 s (driver tick), but media isn't stopped
/// meanwhile — peers keep decrypting the old key until the switch takes.
async fn switch_sender(my_gen: u64) -> bool {
    if !call_keys().lock().unwrap().as_ref().map(|k| k.gen == my_gen && k.switch_owed).unwrap_or(false) {
        return call_keys().lock().unwrap().as_ref().map(|k| k.gen == my_gen).unwrap_or(false);
    }
    let cell = current_call();
    let guard = cell.lock().await;
    // the session under the lock must still be this join's (a newer join bumps the generation first)
    if join_gen_stale(my_gen) {
        return false;
    }
    // read the key in use only NOW, under the session lock (switches serialise on it): a timer and the driver racing
    // each install the latest key, never an older one over a newer (Astra round 4)
    let owed = call_keys().lock().unwrap().as_ref().filter(|k| k.gen == my_gen && k.switch_owed).map(|k| k.cur);
    let Some((key, index)) = owed else { return true };
    match guard.as_ref().map(|c| c.set_own_key(key, index)) {
        Some(Ok(())) => {
            eprintln!("[key-rotate] use #{index}");
            if let Some(k) = call_keys().lock().unwrap().as_mut().filter(|k| k.gen == my_gen && k.cur == (key, index)) {
                k.switch_owed = false;
            }
        }
        Some(Err(e)) => eprintln!("[key-rotate] use #{index} FAILED: {e:#} — retrying"),
        None => eprintln!("[key-rotate] use #{index}: no call session right now — retrying"),
    }
    true
}

/// Wake the rotation driver after `d` (a failed store read is looked at again soon).
fn wake_in(d: std::time::Duration) {
    crate::bridge::runtime().spawn(async move {
        tokio::time::sleep(d).await;
        rotation_wake().notify_one();
    });
}

/// What a planner step asks the driver to do outside the lock.
enum Work {
    Newcomers(Vec<([u8; 16], u8)>, Vec<String>),
    /// the minted key, its recipients, ms until its use
    Mint(([u8; 16], u8), Vec<String>, u64),
    /// a key minted on the spot for a switch to an index we never minted (send it to R)
    Recovered(([u8; 16], u8)),
}

/// The planner moved to `index` (under the caller's lock): our key in use follows it at once. The pending key of that
/// index becomes current; if there is none (a mint that never completed), a key for `index` is minted here
/// (recovery, web Astra round 4: never stay on the leaver's key) and returned so the caller sends it.
fn promote_locked(k: &mut CallKeys, index: u8) -> Option<([u8; 16], u8)> {
    match k.pending.take() {
        Some(p) if p.1 == index => {
            k.cur = p;
            k.switch_owed = true;
            None
        }
        other => {
            k.pending = other.filter(|p| p.1 != index);
            if k.cur.1 == index {
                return None; // already ours
            }
            let (key, _) = crate::e2ee_keys::make_sender_key();
            k.cur = (key, index);
            k.switch_owed = true;
            Some((key, index))
        }
    }
}

fn send_recovered(my_gen: u64, (key, index): ([u8; 16], u8), client: &matrix_sdk::Client, room: &matrix_sdk::Room, user: &str, device: &str) {
    eprintln!("[key-rotate] key #{index} was never minted — minting it now");
    let (c, rm, u, d) = (client.clone(), room.clone(), user.to_string(), device.to_string());
    crate::bridge::runtime().spawn(async move {
        announce_key_to_members(&c, &rm, &u, &d, &[(key, index)], None, Some(my_gen)).await;
        schedule_resends(&c, &rm, &u, &d, my_gen, tokio::time::Instant::now());
    });
}

/// The planner's own switch timer (= the web's `Planner.tick`): a pending key whose time has come goes into use now
/// (tick + promotion under one lock), then the sender switch — also any switch still owed. False = this call is over.
async fn use_due(my_gen: u64, client: &matrix_sdk::Client, room: &matrix_sdk::Room, user: &str, device: &str) -> bool {
    let recovered = {
        let mut g = call_keys().lock().unwrap();
        let Some(k) = g.as_mut().filter(|k| k.gen == my_gen) else { return false };
        let mut rec = Vec::new();
        for a in k.planner.tick(crate::rtc::now_ms_pub()) {
            if let crate::callrules::Action::Use(index) = a {
                rec.extend(promote_locked(k, index));
            }
        }
        rec
    };
    for r in recovered {
        send_recovered(my_gen, r, client, room, user, device);
    }
    switch_sender(my_gen).await
}

/// The resend ladder (callrules::resend_plan / RESEND_AFTER_USE_MS: +2 s, +5 s, +10 s after `anchor` — the switch for
/// a mint, else the failure; the coordinator's rule for both apps): each rung sends the keys of that moment to the
/// devices still owed something in the call's ResendBook (obligations per index: an older key's late delivery never
/// clears a newer one; a superseded key's obligation ends). The switch never waits for these; the 60 s steady announce
/// is the backstop after the last rung.
fn schedule_resends(client: &matrix_sdk::Client, room: &matrix_sdk::Room, user: &str, device: &str, my_gen: u64, anchor: tokio::time::Instant) {
    let (c, rm, u, d) = (client.clone(), room.clone(), user.to_string(), device.to_string());
    crate::bridge::runtime().spawn(async move {
        for at in crate::callrules::RESEND_AFTER_USE_MS {
            tokio::time::sleep_until(anchor + std::time::Duration::from_millis(at)).await;
            if join_gen_stale(my_gen) {
                return;
            }
            let (to, keys) = {
                let mut g = call_keys().lock().unwrap();
                let Some(k) = g.as_mut().filter(|k| k.gen == my_gen) else { return };
                let keys = k.announce_keys();
                let live: Vec<u8> = keys.iter().map(|x| x.1).collect();
                k.resend.keep_only(&live);
                (k.resend.to(), keys)
            };
            if to.is_empty() {
                return;
            }
            eprintln!("[key-rotate] resend +{} s to {} device(s) whose key send failed", at / 1000, to.len());
            announce_key_to_members(&c, &rm, &u, &d, &keys, Some(&to), Some(my_gen)).await;
        }
    });
}

/// The one active call, shared with async tasks (the QObject is `!Send` + lives on
/// the Qt thread, so the session lives here behind an async mutex).
fn current_call() -> Arc<Mutex<Option<CallSession>>> {
    static CALL: OnceLock<Arc<Mutex<Option<CallSession>>>> = OnceLock::new();
    CALL.get_or_init(|| Arc::new(Mutex::new(None))).clone()
}

/// The JoinHandle of `leave_call`'s in-flight teardown task, if any. On app-close,
/// `leave_on_exit` awaits this when it loses the `current_call().take()` race — so the
/// process does NOT exit until the teardown's SFU LeaveRequest has actually been sent
/// (otherwise a window-close right after pressing Hang up orphans a ghost participant that
/// wedges the next rejoin). A `std::sync::Mutex` so the sync `leave_call` can store without
/// awaiting; never held across an `.await`.
fn teardown_handle() -> &'static std::sync::Mutex<Option<tokio::task::JoinHandle<()>>> {
    static H: OnceLock<std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>> = OnceLock::new();
    H.get_or_init(|| std::sync::Mutex::new(None))
}

/// Is there an active call right now? Used by the soundboard to decide between playing a
/// sound and a friendly "join a call" no-op. Tracks `current_call`, which is set in lockstep
/// with the streamer's 2nd-track participant (set on join, cleared on close/leave).
pub async fn in_active_call() -> bool {
    current_call().lock().await.is_some()
}

/// Re-publish the live mic (if in a call) so a changed AGC/NS setting takes effect now,
/// PRESERVING the current mute state. No-op when not in a call — the new persisted value is
/// read on the next mic publish.
/// 4-9 (review): the mic writes' generation (apply_mic) and the newest write's value — a write that is no longer the
/// newest skips, and a rebuild started before a newer write publishes that write's value, not its own stale one.
/// R2 (review round): ONE atomic, the generation and that write's value packed (mic_mode::pack_mic), so a reader never
/// sees a new generation with the previous value. Only the Qt thread writes it (apply_mic).
static MIC_APPLY: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(crate::mic_mode::pack_mic(0, true));

/// R2 (assembly-1216 re-review): the generation to capture with a mic state that a task publishes later.
fn mic_gen() -> u64 {
    crate::mic_mode::unpack_mic(MIC_APPLY.load(std::sync::atomic::Ordering::SeqCst)).0
}

/// R2: what a task that captured `captured` at generation `gen0` publishes, decided under the call lock: 4-9's rule (the
/// newest mic write's value when one came after the capture) and, while a moderator's mute holds, muted (a rebuilt or
/// re-published mic never slips out from under it). Every path that writes a captured mic state asks this: the
/// moderator's-unmute restore, a mid-call AGC / noise / echo / device change, Reconnect mic, the join's mute.
fn mic_muted_at_lock(captured: bool, gen0: u64) -> bool {
    let (gen_now, newest) = crate::mic_mode::unpack_mic(MIC_APPLY.load(std::sync::atomic::Ordering::SeqCst));
    crate::mic_mode::late_write_muted(captured, gen0, gen_now, newest, tinhat_streamer::call::i_am_server_muted())
}

/// R2's lab gate (compiled only outside a release: cfg tinhat_env_selftests, and only with TINHAT_LABDRIVE_MICHOLD set;
/// scripts/release-binary-check.sh refuses a binary that names either): the next late mic task waits this long before it
/// takes the call lock, so the gate can put a newer mic choice ahead of it (the order the re-review modelled).
#[cfg(tinhat_env_selftests)]
static LAB_MIC_LATE_HOLD_MS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn lab_mic_late_hold() {
    #[cfg(tinhat_env_selftests)]
    {
        let ms = LAB_MIC_LATE_HOLD_MS.swap(0, std::sync::atomic::Ordering::SeqCst);
        if ms > 0 {
            eprintln!("[call] tinhat-lab-mic-late-hold: the late mic task waits {ms} ms");
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
        }
    }
}

fn republish_live_mic(was_muted: bool) {
    let gen0 = mic_gen();
    crate::bridge::runtime().spawn(async move {
        lab_mic_late_hold().await;
        let cell = current_call();
        let mut guard = cell.lock().await;
        let was_muted = mic_muted_at_lock(was_muted, gen0);
        if let Some(call) = guard.as_mut() {
            if let Err(e) = call.republish_mic(was_muted).await {
                eprintln!("[call] mic re-publish (AGC/NS change) failed: {e}");
            }
        }
    });
}

/// The active call's Matrix room id (CallSession holds the LiveKit room, not the Matrix
/// one). Lets leave-on-exit withdraw our MatrixRTC membership without the (gone) QObject.
/// 10.0: the room a switch_call() is heading for while the previous call tears down.
fn pending_switch() -> &'static std::sync::Mutex<Option<String>> {
    static P: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new();
    P.get_or_init(|| std::sync::Mutex::new(None))
}

/// 10.0: the room we are joining / in / switching to — the incoming-call watcher must not ring
/// for our own call. Set synchronously at the top of join_call (before any await).
fn join_target() -> &'static std::sync::Mutex<Option<String>> {
    static T: std::sync::OnceLock<std::sync::Mutex<Option<String>>> = std::sync::OnceLock::new();
    T.get_or_init(|| std::sync::Mutex::new(None))
}

/// The call we are in is `room_id`'s (joined, not only joining).
pub fn in_call_room(room_id: &str) -> bool {
    active_call_room().lock().unwrap().as_deref() == Some(room_id)
}

pub fn is_our_call_room(room_id: &str) -> bool {
    active_call_room().lock().unwrap().as_deref() == Some(room_id)
        || join_target().lock().unwrap().as_deref() == Some(room_id)
        || pending_switch().lock().unwrap().as_deref() == Some(room_id)
}

fn active_call_room() -> &'static std::sync::Mutex<Option<String>> {
    static R: OnceLock<std::sync::Mutex<Option<String>>> = OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(None))
}

/// Bumped (under the active-call lock) every time the active call is set or cleared: a persona refresh started in one
/// call never writes into the next, even when that is the SAME room left and joined again (review r3).
static CALL_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn set_active_call(room: Option<String>) {
    let mut a = active_call_room().lock().unwrap();
    *a = room;
    CALL_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// The room a join attempt in progress is joining, with that attempt's generation. Owned by a
/// [`JoiningMark`] that lives for the whole `do_join` (set by the newest attempt only, cleared when that
/// attempt returns, success or failure), and it only counts while its generation is current.
fn joining_room() -> &'static std::sync::Mutex<Option<(u64, String)>> {
    static R: OnceLock<std::sync::Mutex<Option<(u64, String)>>> = OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(None))
}

struct JoiningMark(u64);
impl JoiningMark {
    fn set(gen: u64, room_id: &str) -> Self {
        let mut m = joining_room().lock().unwrap();
        // a superseded attempt running late never overwrites a newer one's mark
        let newer = m.as_ref().map(|(g, _)| *g > gen).unwrap_or(false);
        if !newer && !join_gen_stale(gen) {
            *m = Some((gen, room_id.to_string()));
        }
        JoiningMark(gen)
    }
}
impl Drop for JoiningMark {
    fn drop(&mut self) {
        let mut m = joining_room().lock().unwrap();
        if m.as_ref().map(|(g, _)| *g == self.0).unwrap_or(false) {
            *m = None;
        }
    }
}

/// One membership write at a time (12.1.3): a join's publish (do_join, its background retry, the 30-min refresh) and an
/// attempt's withdrawal of the SAME user+device state key must not interleave, or a late withdrawal lands after a newer
/// same-room join's publish and that call goes on without a membership (no keys from peers).
fn membership_write_lock() -> &'static tokio::sync::Mutex<()> {
    static L: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// room id -> the join generation whose membership publish landed last (written under the membership write lock).
fn membership_published() -> &'static std::sync::Mutex<std::collections::HashMap<String, u64>> {
    static M: OnceLock<std::sync::Mutex<std::collections::HashMap<String, u64>>> = OnceLock::new();
    M.get_or_init(Default::default)
}

/// Under the membership write lock: publish our membership for join `my_gen` and record it as this room's latest.
/// `None` = not published because the attempt is already superseded (checked under the lock).
async fn publish_membership_locked(room: &matrix_sdk::Room, svc: &str, my_gen: u64) -> Option<matrix_sdk::Result<()>> {
    let _w = membership_write_lock().lock().await;
    if join_gen_stale(my_gen) {
        return None;
    }
    let r = crate::rtc::join_rtc_session(room, svc).await;
    if r.is_ok() {
        membership_published().lock().unwrap().insert(room.room_id().to_string(), my_gen);
        // superseded WHILE the request ran (a leave's own, unlocked withdrawal may have landed before it): take it back
        // now, still under the lock, so no newer join's publish can come in between
        if join_gen_stale(my_gen) {
            eprintln!("[call] join {my_gen}: superseded while publishing — withdrawing the membership again");
            withdraw_membership_best_effort(room).await;
        }
    }
    Some(r)
}

/// The claim rule (pure): join `my_gen` may withdraw the room's membership unless a NEWER join's publish landed there
/// since (that membership is the newer call's). A newer join that hasn't published yet publishes after us (the lock).
fn withdraw_allowed(my_gen: u64, last_published: Option<u64>) -> bool {
    last_published.map(|g| g <= my_gen).unwrap_or(true)
}

/// Withdraw the membership join `my_gen` published, unless a newer join has published in this room since; under the
/// membership write lock, so a newer join's publish always lands after this withdrawal, never before it.
async fn withdraw_own_membership(room: &matrix_sdk::Room, my_gen: u64) {
    let _w = membership_write_lock().lock().await;
    let last = membership_published().lock().unwrap().get(room.room_id().as_str()).copied();
    if withdraw_allowed(my_gen, last) {
        withdraw_membership_best_effort(room).await;
    } else {
        eprintln!("[call] join {my_gen}: a newer join published in this room — its membership is left alone");
    }
}

/// The call peers' media keys are accepted for (key_intake / keyrules rule 3), with its join generation:
/// a join in progress (its room — peers start pushing keys the moment our membership lands, a moment
/// before `active_call_room` is set — it is the newest intent, so it wins over a call being left), else
/// the active call. The generation changes with every join and leave, so a held key never crosses from
/// one call into the next, even in the same room. None = no call.
/// The LiveKit focus (broker URL) of the call we are in, for [`republish_membership`].
fn active_focus_url() -> &'static std::sync::Mutex<Option<String>> {
    static F: OnceLock<std::sync::Mutex<Option<String>>> = OnceLock::new();
    F.get_or_init(|| std::sync::Mutex::new(None))
}

/// Re-publish our call membership NOW: Pad (pad_ctl.rs, docs/PAD.md) when Settings → Calls → Pad changes its `pad1` cap,
/// and "Never record me" (settings.rs, U9) — both would otherwise wait for the 30-min refresh. The same path as that
/// refresh (join_rtc_session keeps the original created_ts, so no peer rotates its key). Nothing outside a call.
pub(crate) async fn republish_membership(why: &'static str) {
    let my_gen = join_gen().load(std::sync::atomic::Ordering::SeqCst);
    let Some(rid) = active_call_room().lock().unwrap().clone() else { return };
    if current_call().lock().await.is_none() {
        return;
    }
    let Some(svc) = active_focus_url().lock().unwrap().clone() else { return };
    let Some(client) = crate::session::client() else { return };
    let Some(room) = matrix_sdk::ruma::RoomId::parse(rid.as_str()).ok().and_then(|r| client.get_room(&r)) else { return };
    // bound to this join: a leave / rejoin since (it bumps the generation) must not get a stale membership back
    if active_call_room().lock().unwrap().as_deref() != Some(rid.as_str()) || join_gen_stale(my_gen) {
        return;
    }
    // the same path as every membership publish (lock, stale check under it, taken back if superseded meanwhile)
    match publish_membership_locked(&room, &svc, my_gen).await {
        Some(Ok(())) => eprintln!("[call] membership re-published ({why})"),
        Some(Err(e)) => eprintln!("[call] membership re-publish failed: {e}"),
        None => {}
    }
}

pub(crate) fn key_intake_room() -> Option<(String, u64)> {
    if let Some((gen, room)) = joining_room().lock().unwrap().clone() {
        if !join_gen_stale(gen) {
            return Some((room, gen));
        }
    }
    let room = active_call_room().lock().unwrap().clone()?;
    Some((room, join_gen().load(std::sync::atomic::Ordering::SeqCst)))
}

/// Monotonic join-attempt generation, bumped by every `join_call` AND every `leave_call`.
/// A join attempt whose captured generation is no longer current has been SUPERSEDED
/// (the user cancelled it, and possibly already rejoined) and must not run its
/// destructive cleanup. Field incident ("zombie call"): a cancelled join's
/// 15s connect timeout fired ~6s into the NEXT join of the same room — its
/// `abandon_partial_connect()` nulled the new session's keyring and its membership
/// withdrawal tombstoned the fresh membership. Result: minutes of black/silent peers
/// (every arriving key buffered as call_active=false) while the sending peer's encoder
/// was PLI-stormed into a keyframe every 0.6s. Only a manual rejoin fixed it.
fn join_gen() -> &'static std::sync::atomic::AtomicU64 {
    static G: OnceLock<std::sync::atomic::AtomicU64> = OnceLock::new();
    G.get_or_init(|| std::sync::atomic::AtomicU64::new(0))
}

/// True when `my_gen` is no longer the newest join attempt (a later join_call or
/// leave_call has bumped the generation).
fn join_gen_stale(my_gen: u64) -> bool {
    join_gen().load(std::sync::atomic::Ordering::SeqCst) != my_gen
}

/// Count of call teardowns currently in flight (leave_call's + the terminal-disconnect
/// teardown_call_session can overlap). The `hangingUp` rejoin gate must stay closed until
/// the LAST one finishes: each teardown clearing it unconditionally let the faster one
/// re-open the gate while the slower was still about to null active_call_room/
/// call keys — the exact E2EE-killing rejoin race the gate exists to prevent.
fn teardowns_in_flight() -> &'static std::sync::atomic::AtomicU64 {
    static N: OnceLock<std::sync::atomic::AtomicU64> = OnceLock::new();
    N.get_or_init(|| std::sync::atomic::AtomicU64::new(0))
}

/// Instant of the last successful join. Auto-rejoin only fires for a call that had been
/// HEALTHY for a while — a call that dies seconds after joining is a join problem, and
/// auto-retrying that would loop.
fn call_started() -> &'static std::sync::Mutex<Option<std::time::Instant>> {
    static T: OnceLock<std::sync::Mutex<Option<std::time::Instant>>> = OnceLock::new();
    T.get_or_init(|| std::sync::Mutex::new(None))
}

/// Consecutive auto-rejoin attempts; reset whenever a call proves healthy. Capped at
/// `rejoin_rule::MAX_AUTO_REJOINS`, after which the manual Rejoin banner takes over.
fn auto_rejoins() -> &'static std::sync::atomic::AtomicU32 {
    static N: OnceLock<std::sync::atomic::AtomicU32> = OnceLock::new();
    N.get_or_init(|| std::sync::atomic::AtomicU32::new(0))
}
// the cap: crate::rejoin_rule::MAX_AUTO_REJOINS (P14)

/// Pre-drop mic mute, set by the auto-rejoin path and consumed by the next join — a
/// muted user must never be silently rejoined with a HOT mic.
/// 12.1.7: whether a (re)join watches is decided by the watch ledger only (crate::watch_session; the episode a join
/// belongs to), never by the caller: presses start episodes, Leave / sign-out end them, a recovery holds its episode's
/// ticket. The streamer's capture bar follows the episode when its join starts (cleared only by a normal join / Talk).
use crate::watch_session::{ledger as watch_ledger, Decision as WatchDecision, Phase as WatchPhase};

/// 12.2.2: the status line of a share that started: "Sharing screen", plus the fallback note when the zero-copy capture
/// was wanted but did not start (call.rs share_capture_fallback_note).
fn sharing_status_line() -> String {
    sharing_status_for(tinhat_streamer::call::share_capture_fallback_note())
}

fn sharing_status_for(note: Option<&str>) -> String {
    match note {
        Some(n) => format!("Sharing screen ({n})"),
        None => "Sharing screen".to_string(),
    }
}

/// A share that ended on its own is never a frozen picture: it stops, and the call status says so in these words
/// (testvectors/share-stopped, the same in Tin Hat Web). AppCore.qml shows a status that starts with the prefix as a
/// notice with a "Share again" button.
/// The share's capture died on its own: the window or screen being shared is gone.
const SHARE_SOURCE_GONE_STATUS: &str = "Your share stopped: the shared window or screen is gone";
/// Linux: the shared window changed size and the capture could not be started again.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const SHARE_RESIZE_FAILED_STATUS: &str = "Your share stopped: it could not restart after the window changed size";
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const SHARE_RESIZE_GAVE_UP_STATUS: &str = "Your share stopped: the shared window kept changing size";
/// 5-1 (fix1216): what a Leave does at once, on the Qt thread, before its teardown waits for the call's lock (a share
/// restart or a resume may hold it): the mic goes silent, the call's capture leases end (no capture or publish of the
/// call being left can start or commit), and every share resume is cancelled (its carried source closed).
fn leave_now() {
    tinhat_streamer::mic_tx_leave(); // closed until the next join starts (a PTT press meanwhile can't reopen it)
    tinhat_streamer::capture_lease::end_session_now("leave");
    tinhat_streamer::cancel_resume(crate::bridge::runtime().handle());
}

/// 12.1.16 (D02.2): the share came back on its own after an automatic rejoin (same source, no picker)…
const SHARE_BACK_STATUS: &str = "Sharing screen again";
/// …or it could not (the source is gone, the publish failed): the notice with "Share again", as Tin Hat Web always shows.
const SHARE_NOT_BACK_STATUS: &str = "Your share stopped: the call reconnected";
/// 12.1.16 (D02.7): the others in the call are told when someone's share ends — after VIEWER_SHARE_GRACE, and only if
/// that person is still in the call (a leave has its own cue); never the recorder. The web's shareStopped.ts
/// viewerShareEnded (testvectors/share-stopped viewerEnded / viewerGraceMs).
const SHARE_VIEWER_ENDED: &str = "{name} stopped sharing their screen";
const VIEWER_SHARE_GRACE: std::time::Duration = std::time::Duration::from_millis(800);
fn viewer_share_ended_status(name: &str, still_in_call: bool, recorder: bool, sharing_again: bool) -> Option<String> {
    // sharing_again: a new share of theirs is up already (a quality change re-publishes it) — nothing ended
    if !still_in_call || recorder || sharing_again {
        return None;
    }
    Some(SHARE_VIEWER_ENDED.replace("{name}", name))
}

/// 12.1.8 (Astra r2): every teardown is done and no episode is current: nothing of a watch call runs any more — the
/// ledger's bar opens and the streamer's follows it (the one other place the bar opens besides a normal join / Talk).
fn settle_watch_bar() {
    if teardowns_in_flight().load(std::sync::atomic::Ordering::SeqCst) != 0 {
        return;
    }
    let mut l = watch_ledger();
    if l.settled() {
        tinhat_streamer::set_capture_barred(l.bar);
        eprintln!("[watch-ledger] settled: no call, no episode — the capture bar is open again");
    }
}

/// A panic inside a teardown task must not leave the hangingUp gate shut for good (assembly-042 r3 #4): on unwind it
/// does the teardown's bookkeeping (the in-flight count, the gate, the queued join). Disarmed on the normal path.
struct TeardownUnwind {
    qt: Option<cxx_qt::CxxQtThread<qobject::CallController>>,
    armed: bool,
}
impl Drop for TeardownUnwind {
    fn drop(&mut self) {
        if !self.armed || !std::thread::panicking() {
            return;
        }
        eprintln!("[call] a teardown panicked — releasing the hangingUp gate");
        let last = teardowns_in_flight().fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1;
        if let (true, Some(qt)) = (last, self.qt.take()) {
            let _ = qt.queue(|mut o| {
                o.as_mut().set_hanging_up(false);
                o.as_mut().teardown_finished();
            });
        }
    }
}

/// A panic inside a join task must not leave "Connecting…" (and the watch flags) set for good (assembly-042 r3 #4):
/// on unwind the join ends as a failure (the episode is given up; the capture bar stays as it was — fail closed).
struct JoinUnwind {
    qt: cxx_qt::CxxQtThread<qobject::CallController>,
    gen: u64,
}
impl Drop for JoinUnwind {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        eprintln!("[call] the join (gen {}) panicked — ending it", self.gen);
        let gen = self.gen;
        let _ = self.qt.queue(move |mut o| {
            if join_gen_stale(gen) {
                return;
            }
            watch_ledger().gave_up();
            *join_target().lock().unwrap() = None;
            o.as_mut().set_connecting(false);
            o.as_mut().set_reconnecting(false);
            o.as_mut().set_call_failed(true);
            o.as_mut().set_fail_reason(QString::from("something went wrong while joining. Try again."));
            o.as_mut().set_status(QString::from("Couldn't join the call — something went wrong"));
        });
    }
}
/// Pad QOL: this device only watches its call (a Pad receiver is off then; rtc.rs leaves `pad1` out).
/// Watching (assembly-042 review): this device captures and publishes nothing (camera, screen, music, sounds,
/// the join sound) until Talk here; Talk is the one way out of watch mode. Same rule and hint as the web.
pub const WATCH_HINT: &str = "You're watching — tap Talk first";
/// 12.1.6: Watch (join from the Pad without a microphone) is switched off until 12.1.7; the QML hides its entry.
pub const WATCH_AVAILABLE: bool = true; // Pad on the phone, Step A (12.1.9): Watch on (the server-minted subscribe-only token + the leases)
/// Pad on the phone, Step A: shown when Watch begins. Plain: the server refuses anything this device would send while
/// watching (the subscribe-only token); turning the mic off here may lag.
pub const WATCH_MIC_NOTE: &str = "Watching — the mic may take a moment to switch off; nothing is sent";
pub const WATCH_OFF_NOTE: &str = "Watching from here isn't available yet — it comes in a later update";
pub fn watch_refuses() -> bool {
    tinhat_streamer::capture_barred()
}
pub fn watching_now() -> bool {
    tinhat_streamer::capture_barred() || WATCHING.load(std::sync::atomic::Ordering::SeqCst)
}
static WATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Layer 2: since when a watch join has been waiting for revoked captures to end (begin_join).
fn watch_pending_since() -> std::sync::MutexGuard<'static, Option<std::time::Instant>> {
    static M: OnceLock<std::sync::Mutex<Option<std::time::Instant>>> = OnceLock::new();
    M.get_or_init(|| std::sync::Mutex::new(None)).lock().unwrap_or_else(|p| p.into_inner())
}
/// Pad Watch (WATCH-LEASE/DESIGN.md §1.7): while this device is watching (from the Watch press, a queued one too, until a
/// normal join starts) it sends no media key to anyone — whoever asks (a join, a newcomer, a rotation, a resend of an
/// earlier call). It still receives everyone's keys. The web's keys.ts setKeysReceiveOnly.
static KEYS_RECEIVE_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_keys_receive_only(on: bool) {
    if KEYS_RECEIVE_ONLY.swap(on, std::sync::atomic::Ordering::SeqCst) != on {
        eprintln!("[e2ee] receive-only {}", if on { "on (watching)" } else { "off" });
    }
}
pub fn keys_receive_only() -> bool {
    KEYS_RECEIVE_ONLY.load(std::sync::atomic::Ordering::SeqCst)
}

fn rejoin_mic_muted() -> &'static std::sync::Mutex<Option<bool>> {
    static M: OnceLock<std::sync::Mutex<Option<bool>>> = OnceLock::new();
    M.get_or_init(|| std::sync::Mutex::new(None))
}

/// Tear down the active call's session + shared state — close LiveKit (releases camera/mic +
/// disconnects), clear key/registry, and withdraw our MatrixRTC membership. Used by the
/// TERMINAL-DISCONNECT path so a dropped call doesn't leave a zombie capturing session, a ghost
/// `m.call.member` (peers keep seeing us), or stale registries that bleed into the next rejoin.
/// `qt`: when present, `hangingUp` is cleared on the Qt object once teardown finishes —
/// the disconnect path sets it (same gate as leave_call) so a rejoin can't interleave with
/// this teardown; unguarded, the rejoin's freshly-set `active_call_room`/`call keys`
/// got clobbered by the lines below, silently killing E2EE for the whole rejoined call.
/// NOTE: callers must `teardowns_in_flight().fetch_add(1)` on the SPAWNING thread before
/// spawning this — counting inside the task leaves a gap where another teardown's final
/// decrement opens the hangingUp gate before this one is first polled.
async fn teardown_call_session(
    room_id: String,
    qt: Option<cxx_qt::CxxQtThread<qobject::CallController>>,
) {
    crate::afk_ctl::clear_intent(); // a torn-down call must not carry away-state into a rejoin
    let mut unwind = TeardownUnwind { qt: qt.clone(), armed: true };
    let taken = current_call().lock().await.take();
    let close_fut = async {
        if let Some(call) = taken {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(10), call.close()).await;
        }
    };
    let leave_fut = async {
        if let Some(client) = crate::session::client() {
            if let Ok(rid) = matrix_sdk::ruma::RoomId::parse(&room_id) {
                if let Some(room) = client.get_room(&rid) {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(8),
                        crate::rtc::leave_rtc_session(&room),
                    )
                    .await;
                }
            }
        }
    };
    tokio::join!(close_fut, leave_fut);
    set_active_call(None);
    *call_keys().lock().unwrap() = None;
    video_registry().lock().unwrap().clear();
    eprintln!("[call] session torn down after disconnect");
    unwind.armed = false;
    let last = teardowns_in_flight().fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1;
    if let Some(qt) = qt {
        // Clear the rejoin gate only when NO other teardown is still in flight (see
        // teardowns_in_flight) — but always then, regardless of how teardown went.
        // 12.1.7: then a join queued behind it (a press during the teardown) runs, if its episode is still current.
        if last {
            let _ = qt.queue(|mut o| {
                o.as_mut().set_hanging_up(false);
                o.as_mut().teardown_finished();
            });
        }
    }
}

/// 12.1.13 (reconnect-wedge): a share that failed because the call isn't connected waits a moment before it says so,
/// so its line ("Share failed: the call isn't connected") lands after the drop's own status, as on the web. The drop
/// itself already went out (the publish sent it); this only orders the two status lines.
async fn settle_after_not_connected(result: &Result<(), String>) {
    if matches!(result, Err(e) if e == tinhat_streamer::call_health::NOT_CONNECTED_ERR) {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}

/// 12.1.13 (Astra r4): the share's late not-connected line replaces only its own "Preparing…" line or the drop's own
/// status, never "Left call", a newer join's line or anything else that came since (the web's same list).
fn share_line_may_replace(current: &str) -> bool {
    matches!(current, "Preparing screen share…" | "Connection lost — reconnecting…" | "Call ended (connection lost)")
}

/// 12.1.13: the status line of a failed share ("Share failed: the call isn't connected" = call_health::SHARE_NOT_CONNECTED).
fn share_failed_status(e: &str) -> String {
    if e == SHARE_CALL_CHANGED_STATUS {
        return e.to_string(); // (12.3.1: its own words)
    }
    format!("Share failed: {e}")
}

/// 12.3.1 (testvectors/share-sound `shareCallChanged`, the same on web): the picker answered after the person left the
/// call Share was pressed in (and maybe joined another): nothing was started.
const SHARE_CALL_CHANGED_STATUS: &str = "Screen share not started: the call changed while you were choosing what to share.";

/// 12.3.1 (testvectors/share-sound `notConfirmed`, the same on web): a stopped sound share whose unpublish the call
/// did not confirm. Its capture is already off on this computer.
const SOUND_NOT_CONFIRMED_STATUS: &str =
    "Your sound is off on this computer, but the call didn't confirm it. Leave the call if others still hear it.";

/// 12.3.1 (share_sound): what happened to the share picker's sound once the screen share's video was published.
enum ShareSoundStart {
    /// No sound picked, or the very sound already going out (it keeps its owner).
    Left,
    /// Started (or replaced) as the screen share's own.
    Started(String),
    /// The screen share is live without it (the person is told).
    Failed(String),
}

/// 12.3.1 (share_sound): the screen share start on its way (Share pressed, its video not out yet) and the sound picked for
/// it. A pick in the share popover meanwhile replaces the pressed one ("No audio" = none): the share starts the LAST
/// pick, never a sound the person already deselected. ONE pick for every press still on its way (a second Start press
/// is the newest choice; only one share goes live, the other starts nothing), kept until the last of them ends or the
/// share that goes live takes it. The share takes the pick and marks its sound as starting in one step under this lock,
/// so a pick is either still pending here or sees the start in flight (and replaces it). A pick never refreshes the
/// press's stops or call: a stop since the press keeps the start void. `gen` = which presses share it (a press after
/// the pick was taken starts a new one).
struct PendingShareSound {
    gen: u64,
    presses: u32,
    audio: String,
    since: tinhat_streamer::MusicSince,
}
fn pending_share() -> &'static std::sync::Mutex<Option<PendingShareSound>> {
    static P: std::sync::OnceLock<std::sync::Mutex<Option<PendingShareSound>>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}
/// Ends this press's part in the pending pick whatever way its start ends (the pick stays while another press is on its way).
struct PendingShareGuard(u64);
impl Drop for PendingShareGuard {
    fn drop(&mut self) {
        let mut p = pending_share().lock().unwrap();
        if let Some(x) = p.as_mut().filter(|x| x.gen == self.0) {
            x.presses = x.presses.saturating_sub(1);
            if x.presses == 0 {
                *p = None;
            }
        }
    }
}
fn pending_share_begin(audio: &str, since: tinhat_streamer::MusicSince) -> PendingShareGuard {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut p = pending_share().lock().unwrap();
    let (gen, presses) = match p.as_ref() {
        // a second press while one is on its way: its choice is the newest (12.3.1 release review 6b: of the same call only)
        Some(x) if since.session().is_some() && x.since.session() == since.session() => (x.gen, x.presses + 1),
        // none on its way, or one of a call left since (its picker still open): a new pick (that press's guard ends only its own)
        _ => (N.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1, 1),
    };
    *p = Some(PendingShareSound { gen, presses, audio: audio.to_string(), since });
    PendingShareGuard(gen)
}
/// 12.3.1 (release review 6b): another press of this call is still on its way besides `g` (the same pick with more
/// presses, or a newer pick).
fn pending_share_others(g: &PendingShareGuard) -> bool {
    let p = pending_share().lock().unwrap();
    p.as_ref().is_some_and(|x| x.gen != g.0 || x.presses > 1)
}
/// The share's video is out: the last pick since the press(es) and its starting mark (none for "No audio"), in one step.
/// Its pick gone (another press's share took it, went live and ended since): NO sound, never the pressed one.
fn pending_share_take_and_mark(g: &PendingShareGuard, since: tinhat_streamer::MusicSince) -> (String, tinhat_streamer::MusicSince, Option<tinhat_streamer::MusicStarting>) {
    let mut p = pending_share().lock().unwrap();
    let (audio, since) = match p.take() {
        Some(x) if x.gen == g.0 => (x.audio, x.since),
        other => {
            *p = other; // a newer press's pick: not this share's
            (String::new(), since)
        }
    };
    let starting = (!audio.is_empty()).then(|| tinhat_streamer::music_starting_owned(&since)); // (none for "No audio")
    (audio, since, starting)
}

/// 12.3.1 (share_sound): start the share picker's sound AFTER the screen share's video was published, owned by that
/// screen share. Called with the call NOT held (a Leave is never held up by a sound start): `since` = the stops at the
/// Share press, so a stop of this share (or of the sound) from then on voids it, before its capture opens and again at
/// the store under the slot lock; a Leave ends the call's leases at once, so it opens no capture and publishes nothing.
async fn start_owned_share_sound(audio: &str, since: tinhat_streamer::MusicSince, starting: Option<tinhat_streamer::MusicStarting>) -> ShareSoundStart {
    // the sound going out now, from its live publish (the saved choice changes before a start succeeds)
    let live_src = tinhat_streamer::music_live_source().unwrap_or_default();
    let live = tinhat_streamer::is_music_playing().then(|| {
        let owner = if tinhat_streamer::is_music_owned() {
            tinhat_streamer::share_sound::Owner::Screen
        } else {
            tinhat_streamer::share_sound::Owner::Own
        };
        (live_src.as_str(), owner)
    });
    match tinhat_streamer::share_sound::on_share_start(live, audio) {
        tinhat_streamer::share_sound::OnStart::Leave => ShareSoundStart::Left,
        tinhat_streamer::share_sound::OnStart::StartOwned => {
            let _starting = starting; // (marked with the pick: pending_share_take_and_mark)
            match tinhat_streamer::start_music_source_since(Some(audio.to_string()), tinhat_streamer::share_sound::Owner::Screen, since).await {
                Ok(()) => ShareSoundStart::Started(audio.to_string()),
                Err(e) => {
                    eprintln!("[call] the share's sound did not start: {e:#}");
                    ShareSoundStart::Failed(format!("{e:#}"))
                }
            }
        }
    }
}

/// 12.3.1 (share_sound): the start-failure branch of every screen-share start (portal cancelled, the window gone, the
/// publish refused): no sound of that share may go out. Its sound starts only after the video, so normally there is
/// none; this holds the rule even if one were left from before.
async fn share_start_failed_sound<T>(result: &Result<T, String>, pressed: tinhat_streamer::MusicSince, attempt: &PendingShareGuard) {
    if result.is_err() {
        // 12.3.1 (release review 6b): only for its own call and attempt. A picker answering after a Leave (and a join)
        // is not this call's: ending "an owned sound" here counts as a stop for the next call's press and voided its
        // sound. And another press of this call still on its way keeps its sound.
        if pressed.session().is_none() || pressed.session() != tinhat_streamer::music_stops_now().session() || pending_share_others(attempt) {
            return;
        }
        // only with no screen share live: the slot carries no share identity, and an overlapping start that worked
        // keeps its own sound (checked with the call locked)
        let cell = current_call();
        let guard = cell.lock().await;
        let live = guard.as_ref().is_some_and(|c| c.is_sharing());
        if !live && tinhat_streamer::teardown_owned_aux() {
            eprintln!("[call] share did not start: an owned sound was stopped with it");
        }
        drop(guard);
    }
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 0.8.28: restart the camera capture off the Qt thread and re-bind the self-view —
/// the same dance the camera-died retry does. `status` shows while the restart runs.
fn spawn_camera_restart(qt: cxx_qt::CxxQtThread<qobject::CallController>, status: &'static str) {
    crate::bridge::runtime().spawn(async move {
        let _ = qt.queue(move |mut o| o.as_mut().set_status(QString::from(status)));
        let cell = current_call();
        let mut guard = cell.lock().await;
        let Some(call) = guard.as_mut() else { return };
        let result = call.restart_camera();
        drop(guard);
        let _ = qt.queue(move |mut o| match result {
            Ok(ptr) => {
                if ptr != 0 {
                    video_registry().lock().unwrap().insert(SELFVIEW_ID.to_string(), ptr);
                    let cur = o.as_ref().video_tiles().to_string();
                    o.as_mut().set_video_tiles(QString::from(&strip_selfview(&cur)));
                    let cur2 = o.as_ref().video_tiles().to_string();
                    o.as_mut().set_video_tiles(QString::from(&inject_selfview(&cur2)));
                    let g = *o.as_ref().selfview_gen();
                    o.as_mut().set_selfview_gen(g.wrapping_add(1));
                }
                o.as_mut().set_status(QString::from("Camera restarted — waiting for video…"));
            }
            Err(e) => {
                o.as_mut().set_camera_on(false);
                o.as_mut().set_status(QString::from(&format!("Camera restart failed: {e}")));
            }
        });
    });
}

impl qobject::CallController {
    /// = join_call_pressed: a join asked for from outside the controller is a press (a normal join). There is no way
    /// to ask for a watch join here; internal rejoins go through the ledger (run_watch_decision → begin_join).
    pub fn join_call(self: Pin<&mut Self>, room_id: &QString) {
        self.join_call_pressed(room_id);
    }

    /// The phase the watch ledger decides in.
    fn watch_phase(&self) -> WatchPhase {
        if *self.in_call() {
            WatchPhase::Live
        } else if *self.connecting() {
            WatchPhase::Connecting
        } else if *self.hanging_up() {
            WatchPhase::Tearing
        } else {
            WatchPhase::Idle
        }
    }

    /// Carry out a ledger decision: join now, queue behind the teardown, or leave the call up first (a switch).
    fn run_watch_decision(mut self: Pin<&mut Self>, d: WatchDecision, why: &str) {
        match d {
            WatchDecision::None(w) | WatchDecision::Abort(w) => eprintln!("[watch-ledger] {why}: {} ({w})", d.kind()),
            WatchDecision::Leave => {}
            WatchDecision::Queue { id, room, watch } => {
                eprintln!("[watch-ledger] {why}: queue {room} (episode {id}{})", if watch { ", watching" } else { "" });
                *pending_switch().lock().unwrap() = Some(room);
                self.as_mut().set_status(QString::from("Joining as soon as the last call has ended…"));
            }
            WatchDecision::LeaveThenJoin { id, room, watch } => {
                eprintln!("[watch-ledger] {why}: leave, then join {room} (episode {id}{})", if watch { ", watching" } else { "" });
                eprintln!("[call] switch requested -> {room} (leaving the current call first)");
                *pending_switch().lock().unwrap() = Some(room);
                self.as_mut().hang_up();
            }
            WatchDecision::Join { id, room, watch } => {
                eprintln!("[watch-ledger] {why}: join {room} (episode {id}{})", if watch { ", watching" } else { "" });
                self.as_mut().begin_join(id, &QString::from(&room));
            }
        }
    }

    /// Every teardown finished (the hangingUp gate just opened): the join queued behind it, if still current.
    fn teardown_finished(mut self: Pin<&mut Self>) {
        *pending_switch().lock().unwrap() = None;
        let d = watch_ledger().teardown_done();
        if let WatchDecision::Join { ref room, .. } = d {
            eprintln!("[call] switching into {room}");
        } else {
            settle_watch_bar();
        }
        self.as_mut().run_watch_decision(d, "teardown done");
    }

    /// The join of ledger episode `id` really starts: its mode comes from the ledger (start_join), never the caller.
    fn begin_join(mut self: Pin<&mut Self>, id: u64, room_id: &QString) {
        // Block (re)join while a previous hang-up is still tearing down: rejoining before
        // CallSession::close() finishes leaves TWO live participants under our identity
        // (user:device) and the SFU wedges the new join in "connecting" forever.
        if *self.in_call() || *self.connecting() || *self.hanging_up() {
            eprintln!("[call] join refused: in_call={} connecting={} hanging_up={}", *self.in_call(), *self.connecting(), *self.hanging_up());
            return;
        }
        // Layer 2 "Watch pending": a watch join starts only once every revoked capture has come back and been stopped
        // (capture_lease::pending() = 0) — never on a timeout: after 15 s it gives up instead
        if watch_ledger().watching() && tinhat_streamer::capture_lease::pending() > 0 {
            let waited = watch_pending_since().get_or_insert_with(std::time::Instant::now).elapsed();
            if waited > std::time::Duration::from_secs(15) {
                *watch_pending_since() = None;
                eprintln!("[lease] episode {id}: a capture didn't stop within 15 s — not starting the watch");
                watch_ledger().gave_up();
                self.as_mut().set_status(QString::from("Couldn't start watching — a microphone or screen capture didn't stop. Try again."));
                return;
            }
            let qt = self.qt_thread();
            let rid = room_id.clone();
            crate::bridge::runtime().spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                let _ = qt.queue(move |mut o| o.as_mut().begin_join(id, &rid));
            });
            return;
        }
        *watch_pending_since() = None;
        // the ledger's word on this episode (and the capture bar follows it, below, before anything connects)
        let Some(watch) = watch_ledger().start_join(id) else {
            eprintln!("[watch-ledger] episode {id} is no longer current — not joining {room_id}");
            return;
        };
        let room_id = room_id.to_string();
        *join_target().lock().unwrap() = Some(room_id.clone()); // 10.0: the watcher must not ring for this room
        self.as_mut().set_room_id(QString::from(&room_id));
        self.as_mut().set_connecting(true);
        self.as_mut().set_status(QString::from("Joining call…"));

        // This attempt's generation. Any later join_call/leave_call bump supersedes us:
        // every cleanup/registration below must check join_gen_stale(my_gen) first.
        let my_gen = join_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        tinhat_streamer::mic_tx_new_call(); // 5-1: a new call: the mic gate follows this call's intent again
        // 10.1 (TH-CALL-02): a plain join starts unmuted, so clear whatever the LAST call left in
        // mic_muted now — from here until the join completes, mic_muted is the user's intent for
        // THIS call (they may press mute while "Connecting…"; the Ok branch honours it).
        if rejoin_mic_muted().lock().unwrap().is_none() {
            self.as_mut().set_mic_muted(false);
            tinhat_streamer::set_mic_tx_muted(false); // 5-1: the mic gate mirrors the intent (Qt thread only)
        }
        self.as_mut().set_fail_reason(QString::default());
        // RBAC: a new call starts with no moderation state (removedBy is "cleared on the next join").
        self.as_mut().set_removed_by(QString::default());
        self.as_mut().set_server_muted(false);
        self.as_mut().set_server_muted_by(QString::default());
        // 10.5 (Astra 2026-09-22 #2): push-to-talk mutes the mic BEFORE it is published and captured;
        // applied after the join (as first written) the room went out live for the seconds in between.
        let ptt_muted = Self::ptt_target_muted(*self.push_to_talk(), *self.ptt_speaking(), false);
        if ptt_muted {
            self.as_mut().set_mic_muted(true);
            tinhat_streamer::set_mic_tx_muted(true); // 5-1: the mic gate mirrors the intent (Qt thread only)
        }
        // Pad QOL: a watch join (the ledger's episode is a watching one): capture barred + deafened BEFORE connect, so
        // nothing is captured and every remote track subscribed during connect starts cut
        tinhat_streamer::set_capture_barred(watch);
        set_keys_receive_only(watch); // a watch join sends no media key; a normal join (a press) announces again
        if watch {
            // a meter still running from before the watch stops now (off the Qt thread: NULLing can block)
            crate::bridge::runtime().spawn_blocking(tinhat_streamer::retire_mic_monitor_if_barred);
            crate::bridge::runtime().spawn_blocking(tinhat_streamer::retire_output_taps_if_barred); // round 10
            crate::bridge::runtime().spawn_blocking(tinhat_streamer::voicenote::retire_if_barred); // voice notes: into review
        }
        WATCHING.store(watch, std::sync::atomic::Ordering::SeqCst);
        self.as_mut().set_watching(watch);
        self.as_mut().set_no_capture(watch);
        if watch {
            self.as_mut().set_mic_muted(true);
            tinhat_streamer::set_mic_tx_muted(true); // 5-1: the mic gate mirrors the intent (Qt thread only)
            tinhat_streamer::set_deafened(true);
            self.as_mut().set_deafened(true);
            eprintln!("[call] joining {room_id} to WATCH (no mic, deafened)");
        }
        let qt = self.qt_thread();
        let unwind_qt = qt.clone();
        crate::bridge::runtime().spawn(async move {
            let _unwind = JoinUnwind { qt: unwind_qt, gen: my_gen };
            // Auto-rejoin restores the pre-drop mute; a plain user-initiated join starts
            // unmuted as before (the cell is only ever set by the auto-rejoin path).
            let start_muted = rejoin_mic_muted().lock().unwrap().take().unwrap_or(false) || ptt_muted;
            match do_join(&room_id, start_muted, my_gen, watch).await {
                Ok(mut rx) => {
                    // Superseded between do_join's guarded store and here (the user
                    // cancelled and possibly rejoined): stand down WITHOUT touching
                    // current_call — it may already hold the NEWER attempt's session,
                    // and whoever bumped the generation (leave_call's teardown or the
                    // next join's leftover-session close) owns closing ours.
                    if join_gen_stale(my_gen) {
                        eprintln!("[call] join (gen {my_gen}) superseded after connect — standing down");
                        return;
                    }
                    // Auto-end screen shares whose capture dies on its own — on Windows
                    // that's "the shared window was closed" (WGC posts a bus error).
                    // Without this the share zombie-froze on the last frame while the
                    // UI still said "Sharing" (live friends feedback). Linux too since 12.1.15:
                    // a closed window ("stream error: target not found") left the same zombie.
                    // (A shared window that only changed SIZE is restarted instead: the next hook.)
                    {
                        let qt_hook = qt.clone();
                        let hook = std::sync::Arc::new(move |sid: String| {
                            let qt_hook = qt_hook.clone();
                            crate::bridge::runtime().spawn(async move {
                                let cell = current_call();
                                let mut guard = cell.lock().await;
                                // (only the share that died: by now another one may be live. The UI update is
                                // queued with the call still locked, so a share started after it updates after it.)
                                let Some(call) = guard.as_mut() else { return };
                                if call.stop_screenshare_if(&sid).await {
                                    let _ = qt_hook.queue(|mut o| {
                                        o.as_mut().set_sharing(false);
                                        o.as_mut().set_status(QString::from(SHARE_SOURCE_GONE_STATUS));
                                        o.as_mut().after_share_end(); // 12.3.1
                                    });
                                }
                                drop(guard);
                            });
                        });
                        let cell = current_call();
                        let mut guard = cell.lock().await;
                        if let Some(call) = guard.as_mut() {
                            call.set_share_dead_hook(hook);
                        }
                    }
                    // Linux: a shared window that changed size. GStreamer's PipeWire source cannot follow the
                    // compositor's new format (KWin 6.8: "stream error: unhandled format", capture dead), so the
                    // capture restarts on the same portal session: no new dialog, the size learned again. Paced
                    // (streamer ShareResizeBackoff, per share): a window being dragged changes size many times a
                    // second. `sid` = the share the change was seen on; `wait` = None: too many in a row, give up.
                    #[cfg(target_os = "linux")]
                    {
                        let qt_hook = qt.clone();
                        let hook = std::sync::Arc::new(move |sid: String, wait: Option<std::time::Duration>| {
                            let qt_hook = qt_hook.clone();
                            crate::bridge::runtime().spawn(async move {
                                if let Some(wait) = wait {
                                    tokio::time::sleep(wait).await;
                                }
                                let cell = current_call();
                                let mut guard = cell.lock().await;
                                let Some(call) = guard.as_mut() else { return };
                                // Some(text) = that share is over, say why (nothing when it was no longer the live one)
                                let ended: Option<&'static str> = match wait {
                                    Some(_) => match call.restart_screenshare_resized(&sid).await {
                                        Ok(_) => None,
                                        Err(e) => {
                                            eprintln!("[call] share restart after a size change failed: {e}");
                                            Some(SHARE_RESIZE_FAILED_STATUS)
                                        }
                                    },
                                    None => {
                                        let was_live = call.stop_screenshare_if(&sid).await;
                                        if was_live {
                                            eprintln!("[call] the shared source keeps changing size: the share is ended");
                                        }
                                        was_live.then_some(SHARE_RESIZE_GAVE_UP_STATUS)
                                    }
                                };
                                // (queued with the call still locked: a share started after this updates the UI after it)
                                if let Some(text) = ended {
                                    let _ = qt_hook.queue(move |mut o| {
                                        o.as_mut().set_sharing(false);
                                        o.as_mut().set_status(QString::from(text));
                                        o.as_mut().after_share_end(); // 12.3.1
                                    });
                                }
                                drop(guard);
                            });
                        });
                        let cell = current_call();
                        let mut guard = cell.lock().await;
                        if let Some(call) = guard.as_mut() {
                            call.set_share_resized_hook(hook);
                        }
                    }
                    // Camera capture died on its own (virtual-cam input hogging — see
                    // camera_dead_hook): retry ONCE after a grace delay so a frame
                    // server (NVIDIA Broadcast) can re-acquire the physical camera we
                    // may have just released. 10s cooldown stops a dead-for-real
                    // camera from retry-looping.
                    {
                        let qt_hook = qt.clone();
                        let hook = std::sync::Arc::new(move || {
                            use std::sync::atomic::{AtomicU64, Ordering};
                            static LAST_RETRY: AtomicU64 = AtomicU64::new(0);
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map(|d| d.as_secs())
                                .unwrap_or(0);
                            if now.saturating_sub(LAST_RETRY.load(Ordering::Relaxed)) < 10 {
                                let qt_give_up = qt_hook.clone();
                                let _ = qt_give_up.queue(|mut o| {
                                    o.as_mut().set_camera_on(false);
                                    o.as_mut().set_status(QString::from(
                                        "Camera feed keeps dying — if this is a virtual camera \
                                         (NVIDIA Broadcast), make sure its input camera isn't in \
                                         use by another app (or by this one).",
                                    ));
                                });
                                return;
                            }
                            LAST_RETRY.store(now, Ordering::Relaxed);
                            let qt_retry = qt_hook.clone();
                            crate::bridge::runtime().spawn(async move {
                                let _ = qt_retry.queue(|mut o| {
                                    o.as_mut().set_status(QString::from(
                                        "Camera feed died — retrying in a moment (virtual cameras \
                                         can take a few seconds to start)…",
                                    ));
                                });
                                tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
                                let cell = current_call();
                                let mut guard = cell.lock().await;
                                let Some(call) = guard.as_mut() else { return };
                                let result = call.restart_camera();
                                drop(guard);
                                // Same selfview re-bind dance as set_camera: a nonzero
                                // ptr means the rebuilt pipeline must be re-attached by
                                // bouncing the self-view tile.
                                let _ = qt_retry.queue(move |mut o| match result {
                                    Ok(ptr) => {
                                        if ptr != 0 {
                                            video_registry()
                                                .lock()
                                                .unwrap()
                                                .insert(SELFVIEW_ID.to_string(), ptr);
                                            let cur = o.as_ref().video_tiles().to_string();
                                            o.as_mut().set_video_tiles(QString::from(&strip_selfview(&cur)));
                                            let cur2 = o.as_ref().video_tiles().to_string();
                                            o.as_mut().set_video_tiles(QString::from(&inject_selfview(&cur2)));
                                            let g = *o.as_ref().selfview_gen();
                                            o.as_mut().set_selfview_gen(g.wrapping_add(1));
                                        }
                                        // Honest wording: restart_camera returning Ok only
                                        // means the pipeline STARTED — no frame has been
                                        // captured yet ("Camera recovered" used to appear
                                        // on a pipeline that died again seconds later).
                                        // A repeat death re-fires the dead hook (now also
                                        // armed on retried pipelines) and lands in the
                                        // "camera keeps dying" branch above.
                                        o.as_mut().set_status(QString::from(
                                            "Camera restarted — waiting for video…",
                                        ));
                                    }
                                    Err(e) => {
                                        o.as_mut().set_camera_on(false);
                                        o.as_mut().set_status(QString::from(&format!(
                                            "Camera retry failed: {e}"
                                        )));
                                    }
                                });
                            });
                        });
                        let cell = current_call();
                        let mut guard = cell.lock().await;
                        if let Some(call) = guard.as_mut() {
                            call.set_camera_dead_hook(hook);
                        }
                    }
                    // 0.8.28: the camera capture went QUIET — frames stopped while
                    // the pipeline still said PLAYING and the keepalive re-pushed a frozen
                    // picture to everyone (an Insta360 webcam: 30 s+ stretches, 27 in one night;
                    // the fix people found was camera off / camera on). Restart the capture
                    // automatically, bounded: one per 20 s, three per 10 minutes — after
                    // that the frozen-frame keepalive stays and the status line says what to
                    // try (USB bandwidth / another app / another port).
                    {
                        let qt_hook = qt.clone();
                        let hook = std::sync::Arc::new(move |quiet_ms: u64| {
                            use std::sync::atomic::{AtomicU64, Ordering};
                            static LAST_AUTO: AtomicU64 = AtomicU64::new(0);
                            static WINDOW_START: AtomicU64 = AtomicU64::new(0);
                            static WINDOW_COUNT: AtomicU64 = AtomicU64::new(0);
                            let now = unix_secs();
                            if now.saturating_sub(LAST_AUTO.load(Ordering::Relaxed)) < 20 {
                                return;
                            }
                            if now.saturating_sub(WINDOW_START.load(Ordering::Relaxed)) > 600 {
                                WINDOW_START.store(now, Ordering::Relaxed);
                                WINDOW_COUNT.store(0, Ordering::Relaxed);
                            }
                            let n = WINDOW_COUNT.fetch_add(1, Ordering::Relaxed) + 1;
                            LAST_AUTO.store(now, Ordering::Relaxed);
                            if n > 3 {
                                eprintln!(
                                    "[camera] capture quiet again ({quiet_ms} ms) — {n} stalls in 10 min, \
                                     not auto-restarting any more (frozen-frame keepalive stays)"
                                );
                                let _ = qt_hook.queue(|mut o| {
                                    o.as_mut().set_status(QString::from(
                                        "Camera keeps stalling — try another USB port or camera, or turn it off and on",
                                    ));
                                });
                                return;
                            }
                            eprintln!(
                                "[camera] capture quiet for {quiet_ms} ms — restarting the capture \
                                 (auto, like camera off/on; {n}/3 this 10 min)"
                            );
                            spawn_camera_restart(qt_hook.clone(), "Camera stalled — restarting its capture…");
                        });
                        let cell = current_call();
                        let mut guard = cell.lock().await;
                        if let Some(call) = guard.as_mut() {
                            call.set_camera_quiet_hook(hook);
                        }
                    }
                    // Auto-resolution refit (both platforms): the stats governor picked
                    // a new rung — re-publish the share through the SAME bounded path a
                    // manual quality change takes, and say so in the status line.
                    {
                        let qt_hook = qt.clone();
                        tinhat_streamer::call::set_share_refit_hook(std::sync::Arc::new(
                            move || {
                                let qt_inner = qt_hook.clone();
                                let _ = qt_inner.queue(|mut o| {
                                    if *o.sharing() {
                                        let (w, h) = {
                                            let r = tinhat_streamer::auto_rung();
                                            (r.0, r.1)
                                        };
                                        o.as_mut().set_status(QString::from(&format!(
                                            "Share auto-fit: adjusting to {w}x{h} for your connection"
                                        )));
                                        o.as_mut().restart_share_if_live();
                                    }
                                });
                            },
                        ));
                    }
                    // Mark the self-view present + publish the authoritative tiles JSON
                    // SYNCHRONOUSLY (off the Qt thread, so neither can be lost if a queued
                    // closure is dropped). The polled `refresh_video_tiles` applies `desired`
                    // to QML, so the grid self-heals even if a closure below never runs.
                    selfview_active().store(true, std::sync::atomic::Ordering::Relaxed);
                    *call_started().lock().unwrap() = Some(std::time::Instant::now());
                    // Our join sound, published into the call we just joined (QOL 1.5.2).
                    // Detached: a slow or missing sound must never delay being IN the call.
                    // Watching publishes nothing: no join sound either (assembly-042 review).
                    if !WATCHING.load(std::sync::atomic::Ordering::SeqCst) {
                        let rid = room_id.clone();
                        tokio::spawn(async move { crate::joinsound::play_on_join(&rid).await });
                    }
                    // RBAC: my permissions in this room, computed BEFORE the drain below
                    // processes the seeded ParticipantJoined burst (auto re-enforcement of
                    // peers already present needs canModerateCall to be right by then).
                    let (perms_json, can_moderate) = compute_call_perms(&room_id).await;
                    can_moderate_flag().store(can_moderate, std::sync::atomic::Ordering::Relaxed);
                    // …and every 30 s for the life of this call (roles change mid-call).
                    {
                        let qt_p = qt.clone();
                        let rid = room_id.clone();
                        crate::bridge::runtime().spawn(async move {
                            loop {
                                tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                                if current_call().lock().await.is_none()
                                    || active_call_room().lock().unwrap().as_deref() != Some(rid.as_str())
                                    || join_gen_stale(my_gen)
                                {
                                    break;
                                }
                                let (json, can) = compute_call_perms(&rid).await;
                                can_moderate_flag().store(can, std::sync::atomic::Ordering::Relaxed);
                                if qt_p.queue(move |mut o| o.as_mut().apply_call_perms(&json, can)).is_err() {
                                    break;
                                }
                            }
                        });
                    }
                    // RBAC: do_join skipped the mic publish because the room state says a
                    // moderator muted me — mirror that into the UI (button locked, banner).
                    let join_muted_by = tinhat_streamer::server_mute_info(&my_call_identity())
                        .map(|(by, name)| moderator_label(&by, &name));
                    let empty = std::collections::HashSet::new();
                    publish_desired(build_tiles(&[], &empty, &empty));
                    let note_room = room_id.clone(); // D09.5 (the closure below would otherwise take room_id)
                    let _ = qt.queue(move |mut o| {
                        o.as_mut().set_connecting(false);
                        o.as_mut().set_in_call(true);
                        o.as_mut().apply_call_perms(&perms_json, can_moderate);
                        o.as_mut().set_server_muted(join_muted_by.is_some());
                        o.as_mut().set_server_muted_by(QString::from(join_muted_by.as_deref().unwrap_or("")));
                        // 10.1 (TH-CALL-02): a mute pressed while "Connecting…" was an intent, not a
                        // glitch — keep it (the button showed red; going live unmuted here was the bug).
                        // 10.5: and push-to-talk means muted until the key is held — a join used to
                        // start LIVE with push-to-talk on (nothing applied it until the first Ctrl press).
                        let want_muted = start_muted
                            || *o.mic_muted()
                            || qobject::CallController::ptt_target_muted(*o.push_to_talk(), *o.ptt_speaking(), false);
                        o.as_mut().set_mic_muted(want_muted);
                        tinhat_streamer::set_mic_tx_muted(want_muted); // 5-1: the mic gate mirrors the intent (Qt thread only)
                        // PAD-PHONE Step B: the handoff starts with the roster (a muted join while my phone transmits)
                        let barrier = JOIN_BARRIER_MUTED.swap(false, std::sync::atomic::Ordering::SeqCst);
                        let acts = {
                            let mic = o.mic_view();
                            handoff().lock().unwrap().joined(crate::persontiles_now_ms(), mic, &phone_view())
                        };
                        let held = acts.contains(&crate::mic_handoff::Act::Mute);
                        o.as_mut().run_handoff(acts);
                        let start_muted = start_muted || barrier;
                        let want_muted = want_muted || held;
                        if want_muted != start_muted {
                            let gen0 = mic_gen(); // R2
                            crate::bridge::runtime().spawn(async move {
                                let cell = current_call();
                                let guard = cell.lock().await;
                                let want_muted = mic_muted_at_lock(want_muted, gen0);
                                if let Some(call) = guard.as_ref() {
                                    call.set_mic_muted(want_muted);
                                }
                            });
                        }
                        // A successful (re)join clears any prior connection-trouble banner.
                        o.as_mut().set_call_failed(false);
                        o.as_mut().set_reconnecting(false);
                        // Authoritatively NOT away on a fresh join — so a Rejoin to the SAME room
                        // never inherits sticky BRB intent and instantly re-arms the away rising
                        // edge (mute mic / unpublish camera / cut audio = "can't recover").
                        crate::afk_ctl::clear_intent();
                        o.as_mut().set_status(QString::from("In call"));
                        // D09.5 (2026-11-13): I started it in a room with members on other servers: they will meet "Join a
                        // call hosted elsewhere?" — tell me (callannounce::start_note)
                        {
                            let rid = note_room;
                            let qt5 = o.qt_thread();
                            crate::bridge::runtime().spawn(async move {
                                let Some(client) = crate::session::client() else { return };
                                let Some(room) = matrix_sdk::ruma::RoomId::parse(rid.as_str()).ok().and_then(|r| client.get_room(&r)) else { return };
                                let me = client.user_id().map(|u| u.to_string()).unwrap_or_default();
                                let members: Vec<String> = room.members_no_sync(matrix_sdk::RoomMemberships::JOIN).await.map(|ms| ms.iter().map(|m| m.user_id().to_string()).collect()).unwrap_or_default();
                                let others_live = crate::ringglue::others_live_rings(&room, &me).await;
                                let alone = others_live == 0;
                                let note = crate::callannounce::start_note(&me, &members, alone);
                                if note.is_empty() {
                                    return;
                                }
                                let _ = qt5.queue(move |mut o| {
                                    if *o.in_call() && o.room_id().to_string() == rid {
                                        o.as_mut().set_status(QString::from(note));
                                    }
                                });
                            });
                        }
                        // Show the local self-view tile from the moment we join (avatar
                        // placeholder until the camera turns on), so the user always has a
                        // square representing their presence — not only once they enable video.
                        let empty = std::collections::HashSet::new();
                        o.as_mut().set_video_tiles(QString::from(&tiles_json_enriched(&[], &empty, &empty)));
                        // Device pickers are now populated LAZILY (on the gear-menu open via
                        // onSettingsRequested), NOT eagerly on join. Scanning Audio/Source on
                        // connect probed the AutoMic/StreamFeed filter-chains' degenerate caps and
                        // spewed a burst of GstIntRange CRITICALs every call. Only the cheap
                        // persisted-toggle mirrors run here.
                        o.as_mut().refresh_mic_denoise(); // mirror persisted denoise toggle
                        o.as_mut().refresh_mic_aec(); // mirror persisted echo-cancel toggle
                        o.as_mut().refresh_mic_apm(); // mirror persisted AGC + NS toggles
                        o.as_mut().refresh_audio_sources(); // mirror persisted share-audio sink (Audio/Sink, no flood)
                    });
                    // D02.2 (12.1.16): the rejoin after a drop brings the share back on the same source (share_carry: only a
                    // share carried for THIS room, fresh; a join of another room closes it). No picker, no gesture.
                    {
                        let qt_s = qt.clone();
                        let rid = room_id.clone();
                        crate::bridge::runtime().spawn(async move {
                            // 5-6 (fix1216): a share live at the drop always ends in the share back or "Share again"
                            let (cast, epoch) = match tinhat_streamer::take_carried_share(&rid).await {
                                tinhat_streamer::Resume::Back(cast, epoch) => (cast, epoch),
                                tinhat_streamer::Resume::Lost => {
                                    eprintln!("[call] the share live at the drop has no source left: Share again");
                                    let _ = qt_s.queue(move |mut o| {
                                        if !join_gen_stale(my_gen) {
                                            o.as_mut().set_status(QString::from(SHARE_NOT_BACK_STATUS));
                                        }
                                    });
                                    return;
                                }
                                tinhat_streamer::Resume::Nothing => return,
                            };
                            let cell = current_call();
                            let mut guard = cell.lock().await;
                            // 5-1 (fix1216): checked AFTER the call is ours — a Leave while this waited for it (or another
                            // join) cancels the resume; a Leave during the publish ends its capture lease (leave_now)
                            let res = match guard.as_mut() {
                                Some(call) if !join_gen_stale(my_gen) && tinhat_streamer::resume_still_wanted(epoch) => {
                                    call.publish_screenshare(cast).await.map_err(|e| format!("{e:#}"))
                                }
                                _ => {
                                    cast.close().await;
                                    eprintln!("[call] share resume cancelled (left the call, or another join)");
                                    return;
                                }
                            };
                            // (queued with the call still locked, as share_screen does: a share that dies at once reports its
                            // "stopped" after this. Review: a Leave or another join since owns the UI — say nothing then.)
                            match res {
                                Ok(()) => {
                                    eprintln!("[call] screen-share back after the rejoin (same source)");
                                    let _ = qt_s.queue(move |mut o| {
                                        if join_gen_stale(my_gen) || !tinhat_streamer::resume_still_wanted(epoch) {
                                            return;
                                        }
                                        o.as_mut().set_sharing(true);
                                        o.as_mut().set_status(QString::from(SHARE_BACK_STATUS));
                                    });
                                }
                                Err(e) => {
                                    eprintln!("[call] screen-share could not come back after the rejoin: {e}");
                                    let _ = qt_s.queue(move |mut o| {
                                        if !join_gen_stale(my_gen) {
                                            o.as_mut().set_status(QString::from(SHARE_NOT_BACK_STATUS));
                                        }
                                    });
                                }
                            }
                        });
                    }
                    // Install peers' E2EE media keys so their audio/video decrypt
                    // (else black tiles + silence). Runs until the call ends.
                    crate::bridge::runtime().spawn(install_peer_keys_loop(room_id.clone()));
                    // Drain remote-video tile events into the QML grid for the call's
                    // life; ends when the call closes (sender dropped).
                    let qt2 = qt.clone();
                    // (tile id, participant identity, is_screenshare) for every subscribed video.
                    let mut tiles: Vec<(String, String, bool)> = Vec::new();
                    // Connected participant identities — drives an AVATAR tile for camera-off /
                    // voice-only peers (so a voice call no longer shows an empty grid).
                    let mut participants: std::collections::HashSet<String> = std::collections::HashSet::new();
                    // Fresh call: clear a stale REC indicator from a previous session.
                    let _ = qt2.queue(|mut o| o.as_mut().set_rec_active(false));
                    // Identities whose MIC is muted — drives the per-tile mic-off glyph.
                    let mut muted: std::collections::HashSet<String> = std::collections::HashSet::new();
                    // RBAC: peers whose room-state mute we already re-enforced this join (cleared
                    // when they leave, so a rejoin is re-enforced again).
                    let mut enforced: std::collections::HashSet<String> = std::collections::HashSet::new();
                    let my_identity = my_call_identity();
                    let chime_gen = CHIME_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                    *unmute_asks().lock().unwrap() = UnmuteAsks::new(chime_gen); // 12.1.17: this call's ask state
                    {
                        let mut pc = person_chimes().lock().unwrap();
                        pc.0.clear();
                        pc.1 = vec![my_identity.clone()];
                    }
                    // Resolve names + pictures up front (tile-avatars: the poll re-applies them when they arrive).
                    request_persona_refresh(&room_id);
                    while let Some(ev) = rx.recv().await {
                        match ev {
                            CallEvent::VideoAdded { id, participant, is_screenshare, track } => {
                                if is_vod_bot(&participant) {
                                    // 0.8.8: the recorder never renders as a tile (it also
                                    // publishes no video; this is a defensive drop).
                                    drop(track);
                                    let _ = (id, is_screenshare);
                                    continue;
                                }
                                if !tiles.iter().any(|(t, _, _)| t == &id) {
                                    tiles.push((id.clone(), participant.clone(), is_screenshare));
                                }
                                participants.insert(participant.clone());
                                let built = build_tiles(&tiles, &participants, &muted);
                                let json = built.json.clone();
                                tinhat_streamer::call::stash_pending_video_track(&id, track);
                                publish_desired(built);
                                eprintln!("[call] drain VideoAdded id={id} ss={is_screenshare} ({} tile(s))", tiles.len());
                                let id2 = id.clone();
                                if let Err(e) = qt2.queue(move |mut o| {
                                    // Build the qml6glsink pipeline HERE (GUI thread) so it renders.
                                    if !video_registry().lock().unwrap().contains_key(&id2) {
                                        if let Some(ptr) =
                                            tinhat_streamer::call::create_video_tile_from_pending(&id2)
                                        {
                                            video_registry().lock().unwrap().insert(id2.clone(), ptr);
                                        }
                                    } else {
                                        tinhat_streamer::call::drop_pending_video_track(&id2);
                                    }
                                    o.as_mut().set_video_tiles(QString::from(&json));
                                }) {
                                    eprintln!("[call] queue VideoAdded({id}) failed: {e:?} — poll/lazy will self-heal");
                                }
                            }
                            CallEvent::VideoRemoved { id } => {
                                // D02.7 (12.1.16): someone's share ended — say so, unless they left (their own cue)
                                if let Some((_, who, true)) = tiles.iter().find(|(t, _, _)| t == &id).cloned() {
                                    let qt_v = qt2.clone();
                                    let rid = room_id.clone();
                                    crate::bridge::runtime().spawn(async move {
                                        tokio::time::sleep(VIEWER_SHARE_GRACE).await;
                                        if active_call_room().lock().unwrap().as_deref() != Some(rid.as_str()) {
                                            return;
                                        }
                                        let name = Some(name_for(&who)).filter(|n| !n.is_empty()).unwrap_or_else(|| {
                                            let m = mxid_of(&who);
                                            m.trim_start_matches('@').split(':').next().unwrap_or("").to_string()
                                        });
                                        // (checked on the Qt thread, where the status is set: a Leave, a rejoin or their new share
                                        // in between wins — review r2)
                                        let _ = qt_v.queue(move |mut o| {
                                            if join_gen_stale(my_gen) {
                                                return;
                                            }
                                            let present = tinhat_streamer::participant_present(&who);
                                            let again = desired_video_tiles().lock().unwrap().raw.as_ref().is_some_and(|raw| {
                                                raw.iter().any(|t| {
                                                    t.get("participant").and_then(serde_json::Value::as_str) == Some(who.as_str())
                                                        && t.get("screenshare").and_then(serde_json::Value::as_bool) == Some(true)
                                                })
                                            });
                                            if let Some(text) = viewer_share_ended_status(&name, present, is_vod_bot(&who), again) {
                                                o.as_mut().set_status(QString::from(&text));
                                            }
                                        });
                                    });
                                }
                                tiles.retain(|(t, _, _)| t != &id);
                                let built = build_tiles(&tiles, &participants, &muted);
                                let json = built.json.clone();
                                tinhat_streamer::call::drop_pending_video_track(&id);
                                publish_desired(built);
                                if let Err(e) = qt2.queue(move |mut o| {
                                    // Teardown ORDER matters (avoids a crash on leave): unbind the
                                    // qml6glsink widget while the QML item still exists, THEN abort
                                    // the feeder + NULL the pipeline, THEN drop the tile from the
                                    // model so QML destroys the delegate/item last.
                                    if let Some(ptr) = video_registry().lock().unwrap().get(&id).copied() {
                                        crate::video::predetach(ptr);
                                    }
                                    tinhat_streamer::call::remove_video_tile(&id);
                                    video_registry().lock().unwrap().remove(&id);
                                    o.as_mut().set_video_tiles(QString::from(&json));
                                }) {
                                    eprintln!("[call] queue VideoRemoved failed: {e:?}");
                                }
                            }
                            CallEvent::ParticipantJoined { identity } => {
                                if is_vod_bot(&identity) {
                                    rotation_sfu_event(&room_id, &identity, false);
                                    // Indicator, not a person (0.8.8). STILL announce our media
                                    // key to it — that is how it can decrypt (and record) us.
                                    crate::bridge::runtime().spawn({
                                        let rid = room_id.clone();
                                        let id = identity.clone();
                                        async move { announce_key_to_peer(rid, id).await; }
                                    });
                                    let _ = qt2.queue(|mut o| o.as_mut().set_rec_active(true));
                                    continue;
                                }
                                participants.insert(identity.clone());
                                rotation_sfu_event(&room_id, &identity, false); // M2: back on the call server
                                // RBAC (§5.4): if the call room's state says this person is
                                // server-muted and I may moderate, re-apply it — the SFU forgot
                                // their permission when they left. Once per identity per join.
                                if can_moderate_flag().load(std::sync::atomic::Ordering::Relaxed)
                                    && enforced.insert(identity.clone())
                                {
                                    let qt3 = qt2.clone();
                                    let rid = room_id.clone();
                                    let id = identity.clone();
                                    crate::bridge::runtime().spawn(async move {
                                        if crate::moderation::read_muted_by(&rid, &mxid_of(&id)).await.is_some() {
                                            eprintln!("[moderation] re-enforcing server mute on {id} (room state says muted)");
                                            moderate_async(qt3, rid, "mute", id, false, NO_CALL, None).await;
                                        }
                                    });
                                }
                                // Perms are cheap (local store) — keep canModerateCall fresh on join events.
                                {
                                    let qt3 = qt2.clone();
                                    let rid = room_id.clone();
                                    crate::bridge::runtime().spawn(async move {
                                        let (json, can) = compute_call_perms(&rid).await;
                                        can_moderate_flag().store(can, std::sync::atomic::Ordering::Relaxed);
                                        let _ = qt3.queue(move |mut o| o.as_mut().apply_call_perms(&json, can));
                                    });
                                }
                                // (Re)announce our media key to this peer over to-device (so a peer
                                // who joins AFTER us can decrypt our media) + refresh names.
                                crate::bridge::runtime().spawn({
                                    let rid = room_id.clone();
                                    let id = identity.clone();
                                    async move {
                                        request_persona_refresh(&rid);
                                        announce_key_to_peer(rid, id).await;
                                    }
                                });
                                let built = build_tiles(&tiles, &participants, &muted);
                                let json = built.json.clone();
                                publish_desired(built);
                                let id_sig = identity.clone();
                                // Step B: the chime is about the PERSON (none for their Pad connection, or a mode switch)
                                let kind = {
                                    let mut pc = person_chimes().lock().unwrap();
                                    pc.1 = std::iter::once(my_call_identity()).chain(participants.iter().cloned()).collect();
                                    let present = pc.1.clone();
                                    let k = pc.0.join(&identity, &chime_attrs, &present, chime_now_ms());
                                    // a person back only after their grace: their owed leave plays first (tick), then the join
                                    let owed = pc.0.tick(&chime_attrs, &present, chime_now_ms());
                                    (owed, k)
                                };
                                let (owed, kind) = kind;
                                let _ = qt2.queue(move |mut o| {
                                    o.as_mut().set_video_tiles(QString::from(&json));
                                    o.as_mut().participant_joined(QString::from(&id_sig));
                                    let current = CHIME_GEN.load(std::sync::atomic::Ordering::SeqCst) == chime_gen;
                                    if owed > 0 && current {
                                        o.as_mut().person_chime(QString::from("leave"));
                                    }
                                    if !kind.is_empty() && current {
                                        o.as_mut().person_chime(QString::from(kind)); // -> join chime
                                    }
                                });
                            }
                            CallEvent::ParticipantLeft { identity } => {
                                if is_vod_bot(&identity) {
                                    rotation_sfu_event(&room_id, &identity, true); // recording off rotates (DESIGN §3.9)
                                    let _ = qt2.queue(|mut o| o.as_mut().set_rec_active(false));
                                    continue;
                                }
                                participants.remove(&identity);
                                muted.remove(&identity);
                                enforced.remove(&identity);
                                // 12.1.17: gone = no hand (their toast gap stays: a rejoin doesn't reset it)
                                {
                                    let mut u = unmute_asks().lock().unwrap();
                                    if u.gen == chime_gen {
                                        u.hands.remove(&identity);
                                        u.held.remove(&identity); // (Stage B #3: and no held ask)
                                    }
                                }
                                push_unmute_hands(&qt2, chime_gen);
                                rotation_sfu_event(&room_id, &identity, true); // M2: gone from the call server
                                let built = build_tiles(&tiles, &participants, &muted);
                                let json = built.json.clone();
                                publish_desired(built);
                                let id_sig = identity.clone();
                                // Step B: a leave chimes only for the person's LAST connection, which waits 5 s for their
                                // next one (a Pad mode switch; since D02.3 any blip), then the tick below decides
                                let kind = {
                                    let mut pc = person_chimes().lock().unwrap();
                                    pc.1 = std::iter::once(my_call_identity()).chain(participants.iter().cloned()).collect();
                                    let present = pc.1.clone();
                                    pc.0.leave(&identity, &chime_attrs, &present, chime_now_ms())
                                };
                                if kind.is_empty() && !person_chimes().lock().unwrap().0.pending.is_empty() {
                                    let qt4 = qt2.clone();
                                    crate::bridge::runtime().spawn(async move {
                                        tokio::time::sleep(std::time::Duration::from_millis(crate::persontiles::PAD_LEAVE_GRACE_MS + 50)).await;
                                        // only for the call it was armed in (review #9), checked UNDER the ledger lock (the
                                        // teardown clears the ledger under it too) and again when the chime is delivered
                                        let n = {
                                            let mut pc = person_chimes().lock().unwrap();
                                            if CHIME_GEN.load(std::sync::atomic::Ordering::SeqCst) != chime_gen {
                                                return;
                                            }
                                            let present = pc.1.clone();
                                            pc.0.tick(&chime_attrs, &present, chime_now_ms())
                                        };
                                        if n > 0 {
                                            let _ = qt4.queue(move |mut o| {
                                                if CHIME_GEN.load(std::sync::atomic::Ordering::SeqCst) == chime_gen {
                                                    o.as_mut().person_chime(QString::from("leave"));
                                                }
                                            });
                                        }
                                    });
                                }
                                let _ = qt2.queue(move |mut o| {
                                    o.as_mut().set_video_tiles(QString::from(&json));
                                    o.as_mut().participant_left(QString::from(&id_sig));
                                    if !kind.is_empty() && CHIME_GEN.load(std::sync::atomic::Ordering::SeqCst) == chime_gen {
                                        o.as_mut().person_chime(QString::from(kind)); // -> leave chime
                                    }
                                });
                            }
                            CallEvent::TrackMuteChanged { identity, category, muted: m } => {
                                if category == "camera" {
                                    // 12.1.3: a muted camera is drawn as the avatar, never frozen on its
                                    // last frame (the SFU's blank frames are never played: they don't decrypt)
                                    let changed = {
                                        let mut set = muted_cameras().lock().unwrap();
                                        if m { set.insert(identity.clone()) } else { set.remove(&identity) }
                                    };
                                    if changed {
                                        eprintln!("[call] remote camera of {identity} {}", if m { "muted: avatar" } else { "unmuted: video" });
                                        let built = build_tiles(&tiles, &participants, &muted);
                                        let json = built.json.clone();
                                        publish_desired(built);
                                        let _ = qt2.queue(move |mut o| o.as_mut().set_video_tiles(QString::from(&json)));
                                    }
                                }
                                if category == "mic" {
                                    if m { muted.insert(identity); } else { muted.remove(&identity); }
                                    let built = build_tiles(&tiles, &participants, &muted);
                                    let json = built.json.clone();
                                    // MUST also publish to desired_tiles, else the 120ms recovery
                                    // poll re-pushes the pre-mute JSON and the glyph flickers off.
                                    publish_desired(built);
                                    let _ = qt2.queue(move |mut o| o.as_mut().set_video_tiles(QString::from(&json)));
                                }
                            }
                            CallEvent::ServerMuteChanged { identity, muted: m, by, by_name, revs } => {
                                // RBAC: the tile shields come from the streamer's map (already
                                // updated) — re-render + bump the rev. For ME: lock/unlock the
                                // mic button; on unlock, go live again unless the user had muted
                                // themselves (Discord behaviour). The SFU dropped our mic track
                                // with the mute, so "live again" means a (re)publish.
                                let mine = identity == my_identity;
                                push_unmute_hands(&qt2, chime_gen); // 12.1.17: an unmuted person's hand goes down
                                if m {
                                    release_held_unmute_ask(&qt2, &room_id, &identity, chime_gen, &revs); // Stage B (#3)
                                }
                                let label = moderator_label(&by, &by_name);
                                let built = build_tiles(&tiles, &participants, &muted);
                                let json = built.json.clone();
                                publish_desired(built);
                                eprintln!(
                                    "[moderation] {identity} server-{} by {label}{}",
                                    if m { "muted" } else { "unmuted" },
                                    if mine { " (me)" } else { "" }
                                );
                                let _ = qt2.queue(move |mut o| {
                                    o.as_mut().set_video_tiles(QString::from(&json));
                                    let r = *o.moderation_rev();
                                    o.as_mut().set_moderation_rev(r.wrapping_add(1));
                                    if !mine {
                                        return;
                                    }
                                    let was = *o.server_muted();
                                    o.as_mut().set_server_muted(m);
                                    o.as_mut().set_server_muted_by(QString::from(if m { label.as_str() } else { "" }));
                                    if m || !was {
                                        return;
                                    }
                                    let want = qobject::CallController::ptt_target_muted(
                                        *o.push_to_talk(),
                                        *o.ptt_speaking(),
                                        *o.mic_muted(),
                                    );
                                    let gen0 = mic_gen(); // R2: a hold / unmute after this point decides, not `want`
                                    crate::bridge::runtime().spawn(async move {
                                        lab_mic_late_hold().await;
                                        let cell = current_call();
                                        let mut guard = cell.lock().await;
                                        let want = mic_muted_at_lock(want, gen0);
                                        let Some(call) = guard.as_mut() else { return };
                                        let r = if call.has_mic() {
                                            call.republish_mic(want).await
                                        } else {
                                            call.publish_mic_muted(want).await
                                        };
                                        match r {
                                            Ok(()) => eprintln!("[moderation] mic back after server unmute (muted={want})"),
                                            Err(e) => eprintln!("[moderation] mic re-publish after server unmute failed: {e}"),
                                        }
                                    });
                                });
                            }
                            CallEvent::UnmuteAsk { identity, revs } => {
                                // 12.1.17: a hand + toast for moderators who outrank them (never an unmute by itself).
                                // Cheap drops first: an ask from someone not server-muted (as far as I know yet) is
                                // held until their mute is announced (Stage B #3), and one ask per asker is decided at
                                // a time.
                                // round 3: by the revisions as the streamer RECEIVED the ask (never the live map)
                                match ask_kept(&identity, &revs, &unmute_scope(&identity)) {
                                    Some(kept) => decide_unmute_ask(&qt2, &room_id, identity, chime_gen, kept),
                                    None => {
                                        if identity != my_identity && participants.contains(&identity) {
                                            hold_unmute_ask(&identity, chime_gen);
                                        }
                                    }
                                }
                            }
                            CallEvent::RemovedByModerator { by, by_name } => {
                                // RBAC: the terminal ConnectionState follows at once and reads
                                // removedBy for its banner text.
                                let label = moderator_label(&by, &by_name);
                                eprintln!("[moderation] {label} disconnected me from the call");
                                let _ = qt2.queue(move |mut o| o.as_mut().set_removed_by(QString::from(&label)));
                            }
                            CallEvent::ConnectionState { reconnecting, disconnected, recoverable } => {
                                rotation_connected(&room_id, !reconnecting && !disconnected); // M2: SFU departures restart
                                if !reconnecting && !disconnected {
                                    // 10.5 (audio review #6): the SDK reports Reconnected even when
                                    // republishing our mic failed — look, and publish it again.
                                    crate::bridge::runtime().spawn(async move {
                                        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
                                        let cell = current_call();
                                        let mut guard = cell.lock().await;
                                        if let Some(call) = guard.as_mut() {
                                            match tokio::time::timeout(std::time::Duration::from_secs(6), call.ensure_mic()).await {
                                                Ok(Ok(true)) => eprintln!("[call] after the reconnect the mic was not published — published it again"),
                                                Ok(Ok(false)) => {}
                                                Ok(Err(e)) => eprintln!("[call] after the reconnect the mic could not be published again: {e:#}"),
                                                Err(_) => eprintln!("[call] after the reconnect, publishing the mic again took over 6 s — the healer retries"),
                                            }
                                        }
                                    });
                                }
                                let rid = room_id.clone();
                                // Auto-rejoin: an unexpected terminal drop of a previously-
                                // HEALTHY call heals itself with a FRESH join (fresh SFU token)
                                // instead of parking on the Rejoin banner. This is the fix for
                                // the observed 10-minute failure mode: the SDK's in-place
                                // reconnect re-presents the ORIGINAL join token, which our SFU
                                // mints with exp=10min — so any signal drop later than that
                                // 401s forever. A full rejoin mints a new token. Guard rails:
                                //   * `recoverable` — never force our way back after a kick /
                                //     duplicate identity / deleted room (server said leave).
                                //   * call_started()==None — leave_call ran; the user hung up
                                //     while this event was in flight. Never resurrect that.
                                //   * P14 (2026-11-13, rejoin_rule.rs): a young call heals too once its
                                //     join had completed (call_started is Some only after Connected); a
                                //     join that never completed is a JOIN problem. Attempts are capped
                                //     at MAX_AUTO_REJOINS before parking on the manual Rejoin banner.
                                let auto_rejoin = if disconnected && recoverable {
                                    match *call_started().lock().unwrap() {
                                        None => false, // user already hung up — stay hung up
                                        Some(t) => {
                                            let healthy = t.elapsed() >= std::time::Duration::from_secs(45);
                                            if healthy {
                                                auto_rejoins().store(0, std::sync::atomic::Ordering::SeqCst);
                                            }
                                            let before = auto_rejoins().fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                            crate::rejoin_rule::auto_rejoin(true, false, healthy, true, before)
                                        }
                                    }
                                } else {
                                    false
                                };
                                // 12.1.7: the ticket the recovery must present (the episode that dropped, in its own
                                // mode); no ticket (nothing to recover, or the call is being left / switched) = no
                                // auto-rejoin. A drop that won't be recovered ends the episode.
                                let ticket = if disconnected { watch_ledger().dropped(&room_id, auto_rejoin) } else { None };
                                let auto_rejoin = auto_rejoin && ticket.is_some();
                                if disconnected && !auto_rejoin {
                                    // This call is over for good — don't let its clock leak
                                    // eligibility into anything later.
                                    *call_started().lock().unwrap() = None;
                                }
                                let queued = qt2.queue(move |mut o| {
                                    o.as_mut().set_reconnecting(reconnecting);
                                    if disconnected {
                                        // Preserve the user's mute across the auto-rejoin: a
                                        // muted user must never be silently rejoined HOT.
                                        if auto_rejoin {
                                            *rejoin_mic_muted().lock().unwrap() = Some(*o.mic_muted());
                                        }
                                        // D02.2 (12.1.16): a share live at the drop comes back with the rejoin, on the same
                                        // source (tinhat_streamer::share_carry; armed before the teardown below starts)
                                        // (5-6: a share restart that lost the call left its source in the carry: still sharing)
                                        let carry_share = auto_rejoin && (*o.sharing() || tinhat_streamer::share_orphan_waiting());
                                        let carry_epoch = tinhat_streamer::resume_epoch(); // 5-1: a Leave from here on voids it
                                        // Terminal drop: replicate leave_call's GUI-side teardown
                                        // ORDER (predetach every sink while the QML items still
                                        // exist, THEN NULL the pipelines, THEN drop the tiles from
                                        // the model) BEFORE the async teardown runs — spawning
                                        // teardown_call_session first let close() free the tile
                                        // pipelines off the Qt thread while video_registry still
                                        // held their pointers (use-after-free on attach/pause).
                                        for (_k, &ptr) in video_registry().lock().unwrap().iter() {
                                            crate::video::predetach(ptr);
                                        }
                                        tinhat_streamer::call::clear_video_tiles();
                                        tinhat_streamer::call::clear_pending_video_tracks();
                                        video_registry().lock().unwrap().clear();
                                        set_desired_tiles("[]");
                                        o.as_mut().set_video_tiles(QString::from("[]"));
                                        selfview_active().store(false, std::sync::atomic::Ordering::Relaxed);
                                        o.as_mut().set_camera_on(false);
                                        // 12.1.13 (reconnect-wedge): a dropped call shares nothing; the teardown below
                                        // stops the capture + encoder (the given-up engine used to keep encoding for 42 min)
                                        o.as_mut().set_sharing(false);
                                        // call_failed drives the red "Call ended — Rejoin" banner.
                                        // While auto-rejoin is working, show the RECONNECTING state
                                        // instead — the banner appears only if we give up (the
                                        // rejoin chain / join-failure path sets it back).
                                        o.as_mut().set_call_failed(!auto_rejoin);
                                        o.as_mut().set_reconnecting(auto_rejoin);
                                        o.as_mut().set_in_call(false);
                                        o.as_mut().set_connecting(false);
                                        // Gate rejoin until the teardown below completes (same
                                        // hangingUp gate as leave_call): a rejoin interleaved with
                                        // teardown had its active_call_room/call keys
                                        // clobbered — E2EE silently dead for the rejoined call.
                                        o.as_mut().set_hanging_up(true);
                                        let removed = o.removed_by().to_string();
                                        o.as_mut().set_status(QString::from(&if !removed.is_empty() {
                                            format!("{removed} disconnected you from the call")
                                        } else if auto_rejoin {
                                            "Connection lost — reconnecting…".to_string()
                                        } else {
                                            "Call ended (connection lost)".to_string()
                                        }));
                                        o.as_mut().clear_moderation_view(); // RBAC: per-call state
                                        // LAST: actually TEAR DOWN the session (release the camera/
                                        // mic + withdraw membership) so we don't zombie-capture or
                                        // leave a ghost participant. Spawned from inside this closure
                                        // so close() always finds the tiles already cleared (no-op).
                                        // If eligible, chain the auto-rejoin AFTER teardown fully
                                        // completes (same hangingUp gate the Rejoin button honors).
                                        let qt3 = o.qt_thread();
                                        // Counted at SPAWN time (not inside the task) so the
                                        // hangingUp gate can never clear in the gap before the
                                        // scheduler first polls this teardown.
                                        teardowns_in_flight().fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                        crate::bridge::runtime().spawn(async move {
                                            if carry_share {
                                                tinhat_streamer::arm_share_carry(&rid, carry_epoch).await;
                                            }
                                            teardown_call_session(rid.clone(), Some(qt3.clone())).await;
                                            if !auto_rejoin {
                                                return;
                                            }
                                            // Brief pause so the SFU forgets the old participant
                                            // before the same identity joins again.
                                            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                                            let n = auto_rejoins().load(std::sync::atomic::Ordering::SeqCst);
                                            eprintln!("[call] auto-rejoin (attempt {n}) after unexpected disconnect");
                                            let _ = qt3.queue(move |mut o| {
                                                // Still parked? The user may have rejoined manually,
                                                // joined elsewhere, hung up during the pause
                                                // (call_started None), or another teardown may run.
                                                let d = if !o.in_call()
                                                    && !o.connecting()
                                                    && !o.hanging_up()
                                                    && call_started().lock().unwrap().is_some()
                                                {
                                                    // 12.1.7: only the episode that dropped, in its own mode (a press /
                                                    // Leave / sign-out since then voided the ticket)
                                                    Some(watch_ledger().recover(ticket))
                                                } else {
                                                    None
                                                };
                                                if let Some(WatchDecision::Join { id, room, watch }) = d.clone().filter(|d| matches!(d, WatchDecision::Join { room, .. } if *room == rid)) {
                                                    eprintln!("[watch-ledger] recovery: join {room} (episode {id}{})", if watch { ", watching" } else { "" });
                                                    o.as_mut().begin_join(id, &QString::from(&room));
                                                } else {
                                                    match d {
                                                        Some(d) => eprintln!("[watch-ledger] recovery of {rid}: {} — not rejoining", d.kind()),
                                                        None => eprintln!("[watch-ledger] recovery of {rid}: not attempted (left, or another join runs)"),
                                                    }
                                                    // Something else took over — stop claiming to
                                                    // reconnect (whatever ran owns the state now),
                                                    // and drop the un-consumed mute restore so it
                                                    // can't leak into an unrelated later join.
                                                    o.as_mut().set_reconnecting(false);
                                                    *rejoin_mic_muted().lock().unwrap() = None;
                                                    crate::bridge::runtime().spawn(tinhat_streamer::drop_carried_share()); // D02.2
                                                }
                                            });
                                        });
                                    } else if !reconnecting {
                                        o.as_mut().set_call_failed(false);
                                    }
                                });
                                if disconnected && queued.is_err() {
                                    // Qt engine gone (shutdown) — the teardown must still run so
                                    // the camera is released and our membership withdrawn.
                                    teardowns_in_flight().fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                                    crate::bridge::runtime().spawn(teardown_call_session(room_id.clone(), None));
                                }
                            }
                        }
                    }
                    // Step B (client review #9): the call's chime state ends with it — a held-back leave of this call
                    // never chimes later (its grace task sees another generation)
                    {
                        let mut pc = person_chimes().lock().unwrap();
                        CHIME_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        pc.0.clear();
                        pc.1.clear();
                    }
                    set_desired_tiles("[]");
                    let _ = qt2.queue(|mut o| {
                        o.as_mut().set_video_tiles(QString::from("[]"));
                        // Drain ended (call closed) — clear reconnecting, but NOT call_failed:
                        // the drain also ends when the terminal-disconnect teardown aborts the
                        // event task, and clearing here dismissed the "Call ended — Rejoin"
                        // banner milliseconds after it appeared. A successful (re)join clears
                        // call_failed itself.
                        o.as_mut().set_reconnecting(false);
                    });
                }
                Err(e) => {
                    eprintln!("[call] join failed: {e}");
                    // A superseded attempt's late failure must not clobber the LIVE
                    // join's UI ("Join failed" toast + connecting=false while the newer
                    // attempt is mid-connect — the misleading toast from 2026-08-19).
                    if join_gen_stale(my_gen) {
                        return;
                    }
                    // M1: the call runs on another server — no failure, the sheet asks the user (callHostPrompt).
                    if let Some(prompt) = e.strip_prefix(HOST_ASK) {
                        let prompt = prompt.to_string();
                        let _ = qt.queue(move |mut o| {
                            o.as_mut().set_connecting(false);
                            o.as_mut().set_reconnecting(false);
                            o.as_mut().set_call_failed(false);
                            o.as_mut().set_status(QString::default());
                            // self-test (the gates' native peer, TINHAT_GUI_AUTOJOIN): the lab answers the sheet
                            if let Some(a) = gui_test_call_host_answer() {
                                let v: serde_json::Value = serde_json::from_str(&prompt).unwrap_or_default();
                                let (room, url) = (v["room"].as_str().unwrap_or("").to_string(), v["serviceUrl"].as_str().unwrap_or("").to_string());
                                eprintln!("[call-host] self-test answer {a:?}");
                                if a == "join" || a == "always" {
                                    o.as_mut().confirm_call_host(&QString::from(&room), &QString::from(&url), a == "always");
                                } else {
                                    o.as_mut().cancel_call_host();
                                }
                                return;
                            }
                            o.as_mut().set_call_host_prompt(QString::from(&prompt));
                        });
                        return;
                    }
                    let reason = join_fail_reason(&e);
                    let _ = qt.queue(move |mut o| {
                        watch_ledger().gave_up(); // 12.1.7: the next join is a press (or nothing)
                        settle_watch_bar();
                        // round 5 (Pad gates): a watch join that failed leaves watch mode — not "watching", not deafened
                        // (the capture bar is the ledger's, settled above)
                        if WATCHING.swap(false, std::sync::atomic::Ordering::SeqCst) || *o.watching() {
                            o.as_mut().set_watching(false);
                            o.as_mut().set_no_capture(tinhat_streamer::capture_barred());
                            tinhat_streamer::set_deafened(false);
                            o.as_mut().set_deafened(false);
                            eprintln!("[call] the watch join failed — out of watch mode");
                        }
                        o.as_mut().set_connecting(false);
                        // 10.1 (TH-CALL-03): EVERY failed join keeps the call panel up with the
                        // banner ("Couldn't join" + Try again). It used to vanish behind a 4 s
                        // toast carrying a raw error — "I clicked the call button and nothing
                        // happened". The auto-rejoin case already worked this way.
                        o.as_mut().set_reconnecting(false);
                        o.as_mut().set_call_failed(true);
                        o.as_mut().set_fail_reason(QString::from(&reason));
                        o.as_mut().set_status(QString::from(&format!("Couldn't join the call — {reason}")));
                    });
                }
            }
        });
    }

    pub fn switch_call(mut self: Pin<&mut Self>, room_id: &QString) {
        let target = room_id.to_string();
        if target.is_empty() {
            return;
        }
        // a switch is a press too: the room it joins is joined normally (assembly-042); only the call actually up or
        // joining in that room stays as it is (12.1.7: the watch ledger; a teardown in flight picks the target up)
        let (phase, cur) = (self.watch_phase(), self.room_id().to_string());
        let d = watch_ledger().press_switch(&target, phase, &cur);
        self.as_mut().run_watch_decision(d, "switch");
    }

    pub fn leave_call(mut self: Pin<&mut Self>) {
        // 4-9 (2026-11-14): leaving ends a push-to-talk hold (mic_mode.rs): a hold kept across the leave opened the next
        // call's mic at its join
        PTT_TAIL_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let (speaking, muted) = crate::mic_mode::leave_hold(*self.push_to_talk(), *self.mic_muted());
        self.as_mut().set_ptt_speaking(speaking);
        if muted && !*self.mic_muted() {
            self.as_mut().force_mic_muted(true); // (the hold's open mic closes at once, not at the teardown)
        }
        // 12.1.7: an explicit leave ends the episode — a recovery or a queued join of it never runs
        watch_ledger().press_leave();
        if *self.hanging_up() {
            // a teardown is already in flight — don't spawn a duplicate; cancel what waits behind it: a queued join /
            // switch, and the auto-rejoin after a drop (assembly-042 r3: Leave during a drop's teardown)
            *pending_switch().lock().unwrap() = None;
            *call_started().lock().unwrap() = None;
            *rejoin_mic_muted().lock().unwrap() = None;
            auto_rejoins().store(0, std::sync::atomic::Ordering::SeqCst);
            leave_now(); // 5-1: no capture of this call starts from here, the mic is silent, no share resume runs
            if *self.reconnecting() {
                self.as_mut().set_reconnecting(false);
                self.as_mut().set_status(QString::from("Left call"));
            }
            self.as_mut().set_watching(false);
            self.as_mut().set_no_capture(false);
            WATCHING.store(false, std::sync::atomic::Ordering::SeqCst);
            return;
        }
        self.as_mut().hang_up();
    }

    /// The hang-up itself (Leave, or a switch leaving the call up first — the switch's target waits in the ledger).
    fn hang_up(mut self: Pin<&mut Self>) {
        if *self.hanging_up() {
            return; // a teardown is already in flight — don't spawn a duplicate
        }
        // Supersede any in-flight join attempt: its timeout/error cleanup checks
        // join_gen_stale and stands down instead of destroying whatever call state the
        // user moves to next (the zombie-call incident, see join_gen).
        join_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        // M1: "Join" on the sheet lasts until the user leaves the call
        host_approvals().lock().unwrap().clear();
        // A deliberate hang-up is not a failure: forget the health clock, any pending
        // auto-rejoin budget, and any un-consumed mute restore so the next call starts
        // with a clean slate.
        *call_started().lock().unwrap() = None;
        auto_rejoins().store(0, std::sync::atomic::Ordering::SeqCst);
        *rejoin_mic_muted().lock().unwrap() = None;
        leave_now(); // 5-1: no capture of this call starts from here, the mic is silent, no share resume runs
        // Pad QOL: the call ends, and so does watching's UI. 12.1.7: the capture bar stays as it is — only the next
        // normal join's start (or Talk here) clears it, so a publish still in flight from a watch call stays refused
        WATCHING.store(false, std::sync::atomic::Ordering::SeqCst);
        self.as_mut().set_watching(false);
        self.as_mut().set_no_capture(false);
        self.as_mut().set_in_call(false);
        self.as_mut().set_sharing(false);
        self.as_mut().set_connecting(false);
        // 10.1: hanging up is also how you dismiss a "Couldn't join" / "connection lost" banner.
        self.as_mut().set_call_failed(false);
        self.as_mut().set_fail_reason(QString::default());
        // hangingUp gates rejoin (see join_call): the LiveKit LeaveRequest + membership
        // withdrawal below are async, and rejoining before they land orphans a ghost
        // participant that wedges the next "connecting". Cleared when teardown completes.
        self.as_mut().set_hanging_up(true);
        self.as_mut().set_deafened(false); // a fresh call starts un-deafened
        self.as_mut().set_game_chat(false); // …and out of game chat (per-call)
        self.as_mut().clear_moderation_view(); // RBAC: serverMuted / callPerms are per-call
        tinhat_streamer::set_local_game_chat(false);
        crate::afk_ctl::clear_intent(); // don't carry BRB into the next call (rejoin would re-arm)
        self.as_mut().set_status(QString::from("Hanging up…"));
        // Teardown order (avoids the participant-leave crash): unbind EVERY tile's
        // qml6glsink widget while the QML items still exist, THEN NULL the pipelines, THEN
        // drop the tiles from the model so QML destroys the delegates last. This MUST
        // include the self-view: when the camera is on, its registry ptr is the live camera
        // pipeline (still PLAYING) whose sink widget points at the self-view item — that
        // item is destroyed synchronously by set_video_tiles("[]") below, while the camera
        // pipeline is only NULLed later (async) in CallSession::close(); unbinding here
        // closes the same sink/QQuickItem race for a camera-on leave.
        for (_k, &ptr) in video_registry().lock().unwrap().iter() {
            crate::video::predetach(ptr);
        }
        tinhat_streamer::call::clear_video_tiles(); // abort feeders + NULL pipelines
        tinhat_streamer::call::clear_pending_video_tracks(); // drop any unbuilt tiles
        // Clear the registry HERE (sync, Qt thread) — the pipelines above are already freed,
        // so attach/pause must not see the stale ptrs during the async close() below.
        video_registry().lock().unwrap().clear();
        set_desired_tiles("[]"); // stop the poll from re-publishing stale tiles
        self.as_mut().set_video_tiles(QString::from("[]")); // QML destroys delegates last
        selfview_active().store(false, std::sync::atomic::Ordering::Relaxed);
        muted_cameras().lock().unwrap().clear(); // 12.1.3: per call
        self.as_mut().set_camera_on(false);
        self.as_mut().set_music_playing(false); // CallSession::close tears the music track down
        let room_id = self.room_id().to_string();
        let qt = self.qt_thread();
        // Counted at SPAWN time (not as the task's first statement): another teardown's
        // final decrement landing before the scheduler first polls this task would see
        // count==0, compute last=true, and open the hangingUp gate while THIS teardown
        // hasn't even started.
        teardowns_in_flight().fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let unwind_qt = qt.clone();
        let handle = crate::bridge::runtime().spawn(async move {
            let mut unwind = TeardownUnwind { qt: Some(unwind_qt), armed: true };
            let cell = current_call();
            let taken = cell.lock().await.take(); // releases the mutex immediately
            // No stored session = the user cancelled a join that was still connecting.
            // Its half-built globals (aux runtime/keyring/AEC — set by the in-flight
            // connect) are cleaned HERE, deterministically, because the superseded
            // attempt's own timeout cleanup now stands down (join_gen guard). Idempotent
            // when there is genuinely nothing to clean.
            if taken.is_none() {
                tinhat_streamer::abandon_partial_connect();
            }

            // Run the LiveKit teardown (close) and the Matrix membership withdrawal
            // CONCURRENTLY. The phone enumerates participants from the m.call.member state
            // event (NOT the SFU), so the withdrawal is what actually removes the ghost — it
            // must NOT be starved by a slow close(). Independent timeouts; both bounded so
            // hangingUp always clears.
            let close_fut = async {
                if let Some(call) = taken {
                    if tokio::time::timeout(std::time::Duration::from_secs(12), call.close())
                        .await
                        .is_err()
                    {
                        eprintln!("[call] WARN: close() exceeded 12s — proceeding with teardown");
                    }
                }
            };
            let leave_fut = async {
                if let Some(client) = crate::session::client() {
                    if let Ok(rid) = matrix_sdk::ruma::RoomId::parse(&room_id) {
                        if let Some(room) = client.get_room(&rid) {
                            match tokio::time::timeout(
                                std::time::Duration::from_secs(8),
                                crate::rtc::leave_rtc_session(&room),
                            )
                            .await
                            {
                                Ok(Ok(())) => eprintln!("[call] membership withdrawn"),
                                Ok(Err(e)) => eprintln!("[call] membership withdrawal failed: {e}"),
                                Err(_) => eprintln!("[call] membership withdrawal timed out"),
                            }
                        }
                    }
                }
            };
            tokio::join!(close_fut, leave_fut);

            set_active_call(None);
            *call_keys().lock().unwrap() = None;
            video_registry().lock().unwrap().clear();
            eprintln!("[call] hangup teardown complete — rejoin unblocked");
            unwind.armed = false;
            // Clear hangingUp only when no OTHER teardown is still in flight (a terminal
            // disconnect's teardown can overlap this one; the gate must outlive BOTH) —
            // but always then, regardless of how teardown went, so the UI never wedges.
            let last = teardowns_in_flight().fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1;
            let _ = qt.queue(move |mut o| {
                if last {
                    o.as_mut().set_hanging_up(false);
                    // 10.0 call switch: the pending target joins the moment the teardown is done (12.1.7: the queued
                    // episode, if still current — a Leave since voided it).
                    let queued = pending_switch().lock().unwrap().is_some();
                    o.as_mut().teardown_finished();
                    if queued {
                        return;
                    }
                }
                o.as_mut().set_status(QString::from("Left call"));
            });
        });
        // Record the in-flight teardown so app-close (leave_on_exit) can wait for it to finish
        // (its SFU LeaveRequest in particular) rather than racing it to process exit.
        *teardown_handle().lock().unwrap() = Some(handle);
    }

    /// Set + persist the screen-share quality; mirror it back to `shareQuality`. If a
    /// share is LIVE, re-publish it at the new quality on the fly (no Stop/Start needed).
    pub fn apply_share_quality(
        mut self: Pin<&mut Self>,
        max_w: u32,
        max_h: u32,
        fps: u32,
        bitrate_kbps: u32,
    ) {
        tinhat_streamer::set_share_quality(max_w, max_h, fps, bitrate_kbps);
        let label = tinhat_streamer::share_quality_label();
        self.as_mut().set_share_quality(QString::from(&label));
        self.as_mut().restart_share_if_live();
    }

    /// TWO-PHASE test, because one number could never answer the question users
    /// actually have ("how good can my share be?"):
    ///
    ///   phase 1 — LINK: a plain HTTPS upload to the server's discard sink. No codec
    ///             involved, so it measures the uplink itself.
    ///   phase 2 — MEDIA: the 20s LiveKit probe from a SCRATCH room
    ///             (`tinhat-conntest-<localpart>-<suffix>`, never a real call room),
    ///             publishing incompressible snow at a 50 Mbps cap.
    ///
    /// Reporting both is the point. The media probe alone is NOT a link measurement:
    /// congestion control only raises its estimate while the sender actually uses its
    /// allocation, so on a machine that cannot encode fast enough the estimate stalls
    /// and the result describes the ENCODER, not the connection (measured: 5.7 Mbps
    /// reported across a path with 33 Gbps of real headroom). With both
    /// numbers we can name the limiter instead of misattributing it to the network.
    ///
    /// Refuses while in a call — the probe would fight the call for the uplink and
    /// poison both measurements.
    pub fn run_connection_test(mut self: Pin<&mut Self>) {
        if *self.in_call() {
            self.as_mut()
                .set_conn_test(QString::from("End the call first — the test needs the line to itself."));
            return;
        }
        // 12.1.8 (Astra r2): watching (or a watch call still settling) publishes nothing, not even the test's pattern
        if watch_ledger().watching() || tinhat_streamer::capture_barred() || *self.connecting() || *self.hanging_up() {
            self.as_mut().set_conn_test(QString::from(WATCH_HINT));
            return;
        }
        self.as_mut()
            .set_conn_test(QString::from("Connection test: measuring your uplink…"));
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            macro_rules! fail {
                ($qt:expr, $msg:expr) => {{
                    let m: String = $msg;
                    let _ = $qt.queue(move |mut o| {
                        o.as_mut()
                            .set_conn_test(QString::from(&format!("Connection test failed: {m}")));
                    });
                    return;
                }};
            }
            // ---- phase 1: raw uplink (no codec in the way) ----------------------
            let link_mbps = uplink_probe().await;
            if let Some(m) = link_mbps {
                let _ = qt.queue(move |mut o| {
                    o.as_mut().set_conn_test(QString::from(&format!(
                        "Uplink {m:.1} Mbps · now measuring the media path (20-45s, until it plateaus)…"
                    )));
                });
            }

            let Some(client) = crate::session::client() else {
                fail!(qt, "not logged in".to_string());
            };
            let localpart: String = client
                .user_id()
                .map(|u| u.localpart().to_string())
                .unwrap_or_else(|| "user".into())
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            // Unique scratch room so two friends testing at once never subscribe each
            // other's 50 Mbps snow.
            let suffix = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() % 100_000)
                .unwrap_or(0);
            let probe_room = format!("tinhat-conntest-{localpart}-{suffix}");
            // the server's own call service, as a call would use (Tin Hat Web's connection test: resolveFocus)
            let focus_url = crate::rtc::focus_service_url(&client).await;
            let cfg = match crate::livekit::request_sfu_config(
                &client,
                &focus_url,
                &probe_room,
            )
            .await
            {
                Ok(c) => c,
                Err(e) => {
                    fail!(qt, format!("token broker refused the probe room ({e})"));
                }
            };
            let _ = qt.queue(|mut o| {
                o.as_mut().set_conn_test(QString::from(
                    "Connection test: probing until the estimate plateaus (20-45s, cap 100 Mbps)…",
                ));
            });
            match tinhat_streamer::connection_probe(&cfg.url, &cfg.jwt, 20).await {
                Ok(r) => {
                    // What the media path actually achieved. `peak_grant` can never
                    // exceed what we managed to send, so this is the SHARE ceiling —
                    // encoder and link together, whichever gave out first.
                    let media = r.peak_grant_kbps as f64 / 1000.0;
                    // The probe caps its own traffic (scratch room, bounded test). A
                    // result pinned at that cap is a FLOOR, not a measurement — the
                    // old verdict compared it against a multi-hundred-Mbps LAN uplink
                    // and could therefore never say anything except "limited by this
                    // computer's encoding" on a fast link, no matter the hardware
                    // (a 9950X3D + 10G user indicted by arithmetic). Within 8%
                    // of the cap ⇒ both sides out-ran the probe; say so.
                    let cap = tinhat_streamer::PROBE_CAP_BPS as f64 / 1_000_000.0;
                    let capped = media >= cap * 0.92;
                    // The probe runs to plateau (45s wall). If the grant was STILL
                    // climbing at the wall, `media` is a floor — the path outlasted
                    // the test, and naming a limiter would be that same lie again.
                    let rising = r.still_rising && !capped;
                    // Name the limiter. If the raw uplink is comfortably above what the
                    // media path reached, the ENCODER — named, so the reader can judge
                    // (software VP9 topping out ≠ NVENC topping out) — is the cap.
                    // An 8 MB sample cannot resolve a very fast link — on a LAN it
                    // finishes in ~20ms and the arithmetic yields silly figures like
                    // "2929 Mbps". Past a point, say "fast" instead of a number we
                    // cannot stand behind; the verdict only needs link vs media.
                    let link_str = |m: f64| {
                        if m >= 200.0 { "200+ Mbps".to_string() } else { format!("{m:.0} Mbps") }
                    };
                    let enc = r.encoder_label;
                    let verdict = match link_mbps {
                        Some(link) if capped => format!(
                            "Uplink {} · share pushed {media:.0} Mbps — the probe's own \
                             {cap:.0} Mbps ceiling; {enc} and your connection both have \
                             headroom beyond every share preset",
                            link_str(link)
                        ),
                        Some(link) if rising => format!(
                            "Uplink {} · share reached {media:.0} Mbps and was still \
                             climbing when the test ended — the real ceiling is higher; \
                             {enc} kept up the whole way",
                            link_str(link)
                        ),
                        Some(link) if link > media * 1.5 => format!(
                            "Uplink {} · share tops out at {media:.1} Mbps — limited by \
                             the {enc} encoder, not your connection",
                            link_str(link)
                        ),
                        Some(link) => format!(
                            "Uplink {} · share tops out at {media:.1} Mbps — \
                             limited by your connection",
                            link_str(link)
                        ),
                        // Uplink probe unavailable (offline sink / blocked): report the
                        // media number alone rather than guessing at a cause.
                        None if capped => format!(
                            "Share pushed {media:.0} Mbps — the probe's own {cap:.0} Mbps \
                             ceiling ({enc})"
                        ),
                        None if rising => format!(
                            "Share reached {media:.0} Mbps, still climbing at test end ({enc})"
                        ),
                        None => format!("Share tops out at {media:.1} Mbps ({enc})"),
                    };
                    let msg = format!(
                        "{verdict} · sustained {:.1} · estimator {:.1} · {}",
                        r.tail_grant_kbps as f64 / 1000.0,
                        r.bwe_kbps as f64 / 1000.0,
                        r.path
                    );
                    eprintln!("[conntest] RESULT: {msg}");
                    let _ = qt.queue(move |mut o| {
                        o.as_mut().set_conn_test(QString::from(&msg));
                    });
                }
                Err(e) => fail!(qt, e.to_string()),
            }
        });
    }

    /// Set + persist the screen-share encoder; mirror the label back to `shareQuality`. If
    /// a share is LIVE, re-publish it with the new encoder on the fly.
    pub fn apply_share_encoder(mut self: Pin<&mut Self>, encoder: i32) {
        tinhat_streamer::set_share_encoder(encoder);
        let label = tinhat_streamer::share_quality_label();
        self.as_mut().set_share_quality(QString::from(&label));
        self.as_mut().restart_share_if_live();
    }

    /// If a screen-share is currently LIVE, rebuild + re-publish it with the CURRENT
    /// (just-persisted) quality/encoder, reusing the open portal session (no re-prompt).
    /// NO-OP if not sharing. Mirrors `set_input`'s restart_mic dispatch: spawn on the
    /// runtime, lock the call, call `restart_screenshare` (bounded internally). On failure
    /// the old share is already torn down, so flip `sharing` off and surface the error.
    fn restart_share_if_live(self: Pin<&mut Self>) {
        if !*self.sharing() {
            return;
        }
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let Some(call) = guard.as_mut() else { return };
            match call.restart_screenshare().await {
                Ok(()) => {
                    let status = sharing_status_line();
                    let _ = qt.queue(move |mut o| o.as_mut().set_status(QString::from(&status)));
                }
                Err(e) => {
                    eprintln!("[call] share quality re-apply failed: {e}");
                    let _ = qt.queue(move |mut o| {
                        o.as_mut().set_sharing(false);
                        o.as_mut().set_status(QString::from(&format!("Share restart failed: {e}")));
                        o.as_mut().after_share_end(); // 12.3.1
                    });
                }
            }
        });
    }

    /// Settings → Calls: the Flatpak + NVIDIA note, as checked once at this start (platform::flatpak_nvidia).
    pub fn gpu_setup_hint(&self) -> QString {
        QString::from(&crate::platform::flatpak_nvidia_settings_hint_at_start())
    }

    /// 12.2.3 (honest encoder text): probe once per run, off the UI thread (an NVIDIA machine opens and closes a CUDA
    /// context and an NVENC session for it), then mirror the key into `shareHwEncoder`. Nothing runs at startup:
    /// the first open of Settings → Calls or the share menu asks.
    /// TINHAT_TEST_SHARE_HW_ENCODER=nvenc-av1|nvenc-h264|vaapi-h264|none (lab builds only) changes ONLY these words
    /// (screenshots of either case on any rig); every share still resolves its own ladder.
    pub fn probe_share_hw_encoder(self: Pin<&mut Self>) {
        static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !self.share_hw_encoder().is_empty() || STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn_blocking(move || {
            // compiled only outside a release (cfg tinhat_env_selftests, build.rs); scripts/release-binary-check.sh
            // refuses a binary that names the variable
            #[cfg(tinhat_env_selftests)]
            let fake = std::env::var("TINHAT_TEST_SHARE_HW_ENCODER")
                .ok()
                .and_then(|t| tinhat_streamer::lk_publish::ShareHwEncoder::from_tag(&t));
            #[cfg(not(tinhat_env_selftests))]
            let fake: Option<tinhat_streamer::lk_publish::ShareHwEncoder> = None;
            let hw = match fake {
                Some(f) => {
                    eprintln!("[encoder] TINHAT_TEST_SHARE_HW_ENCODER: Settings and the share menu show {} (test override; shares are unchanged)", f.tag());
                    f
                }
                None => tinhat_streamer::lk_publish::share_hw_encoder(),
            };
            let _ = qt.queue(move |mut o| o.as_mut().set_share_hw_encoder(QString::from(hw.tag())));
        });
    }

    /// 12.2.2: Settings → Calls → Screen capture (capture.rs share_dmabuf_policy). Windows (item G): Automatic or
    /// Compatible (streamer share_choice.rs: the 12.2.2 path). Elsewhere: "auto".
    pub fn share_capture_mode(&self) -> QString {
        #[cfg(target_os = "linux")]
        return QString::from(tinhat_streamer::capture::share_capture_mode().tag());
        #[cfg(windows)]
        return QString::from(tinhat_streamer::share_choice::win_capture_mode().tag());
        #[cfg(not(any(target_os = "linux", windows)))]
        QString::from("auto")
    }

    pub fn apply_share_capture_mode(mut self: Pin<&mut Self>, tag: &QString) {
        #[cfg(target_os = "linux")]
        {
            let Some(m) = tinhat_streamer::capture::ShareCaptureMode::from_tag(&tag.to_string()) else { return };
            if m == tinhat_streamer::capture::share_capture_mode() {
                return;
            }
            tinhat_streamer::capture::set_share_capture_mode(m);
            eprintln!("[call] screen capture choice: {}", m.tag());
            self.as_mut().restart_share_if_live();
        }
        #[cfg(windows)]
        {
            use tinhat_streamer::share_choice as sc;
            let Some(m) = sc::WinCaptureMode::from_tag(&tag.to_string()) else { return };
            if m == sc::win_capture_mode() {
                return;
            }
            // astra round 1 (P2): a choice that did not save must not look applied (the restart would reread the old one)
            if let Err(e) = sc::set_win_capture_mode(m) {
                eprintln!("[call] screen capture choice {} NOT saved: {e}", m.tag());
                return;
            }
            eprintln!("[call] screen capture choice: {}", m.tag());
            self.as_mut().restart_share_if_live();
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        let _ = (&mut self, tag);
    }

    /// Item G: Settings → Calls → Capture method (Windows monitors; streamer share_choice.rs). Elsewhere: "auto".
    pub fn share_capture_api(&self) -> QString {
        #[cfg(windows)]
        return QString::from(tinhat_streamer::share_choice::capture_api_choice().tag());
        #[cfg(not(windows))]
        QString::from("auto")
    }

    /// Item G: the Automatic capture method's meaning (share_choice::AUTO_MONITOR_CAPTURE_WGC), for the row's words.
    pub fn share_capture_api_auto(&self) -> QString {
        QString::from(if tinhat_streamer::share_choice::AUTO_MONITOR_CAPTURE_WGC { "wgc" } else { "dxgi" })
    }

    pub fn apply_share_capture_api(mut self: Pin<&mut Self>, tag: &QString) {
        #[cfg(windows)]
        {
            use tinhat_streamer::share_choice as sc;
            let Some(c) = sc::CaptureApiChoice::from_tag(&tag.to_string()) else { return };
            if c == sc::capture_api_choice() {
                return;
            }
            if let Err(e) = sc::set_capture_api_choice(c) {
                eprintln!("[call] capture method choice {} NOT saved: {e}", c.tag());
                return;
            }
            eprintln!("[call] capture method choice: {}", c.tag());
            self.as_mut().restart_share_if_live();
        }
        #[cfg(not(windows))]
        let _ = (&mut self, tag);
    }
    /// Load the persisted screen-share quality into the `shareQuality` qproperty.
    pub fn refresh_share_quality(mut self: Pin<&mut Self>) {
        let label = tinhat_streamer::share_quality_label();
        self.as_mut().set_share_quality(QString::from(&label));
        self.as_mut().set_share_effort(QString::from(tinhat_streamer::lk_publish::share_effort().tag()));
    }

    /// 12.2.2: the GPU share encoder effort (lk_publish ShareEffort).
    pub fn apply_share_effort(mut self: Pin<&mut Self>, tag: &QString) {
        let Some(e) = tinhat_streamer::lk_publish::ShareEffort::from_tag(&tag.to_string()) else { return };
        let changed = e != tinhat_streamer::lk_publish::share_effort();
        tinhat_streamer::lk_publish::set_share_effort(e);
        self.as_mut().set_share_effort(QString::from(e.tag()));
        if changed {
            eprintln!("[call] GPU share encoder effort: {}", e.tag());
            self.as_mut().restart_share_if_live();
        }
    }

    /// Set + persist the CAMERA quality; mirror it back to `camQuality`. A live camera is
    /// fully RE-PUBLISHED (encoding + simulcast layers are locked at publish time — the
    /// capture-only `restart_camera` can't change them).
    pub fn apply_cam_quality(
        mut self: Pin<&mut Self>,
        w: u32,
        h: u32,
        fps: u32,
        bitrate_kbps: u32,
    ) {
        tinhat_streamer::camera::set_cam_quality(w, h, fps, bitrate_kbps);
        let label = tinhat_streamer::camera::cam_quality_label();
        self.as_mut().set_cam_quality(QString::from(&label));
        self.as_mut().republish_camera_if_live();
    }

    /// Set + persist camera simulcast; mirror the label; re-publish a live camera.
    pub fn apply_cam_simulcast(mut self: Pin<&mut Self>, on: bool) {
        tinhat_streamer::camera::set_cam_simulcast(on);
        let label = tinhat_streamer::camera::cam_quality_label();
        self.as_mut().set_cam_quality(QString::from(&label));
        self.as_mut().republish_camera_if_live();
    }

    /// Load the persisted camera quality into the `camQuality` qproperty.
    pub fn refresh_cam_quality(mut self: Pin<&mut Self>) {
        let label = tinhat_streamer::camera::cam_quality_label();
        self.as_mut().set_cam_quality(QString::from(&label));
        self.as_mut().set_cam_encoder(QString::from(tinhat_streamer::camera::camera_encoder_mode().tag()));
    }

    /// 12.2.2: the camera encoder choice (camera.rs camera_encoder).
    pub fn apply_cam_encoder(mut self: Pin<&mut Self>, tag: &QString) {
        let Some(m) = tinhat_streamer::camera::CameraEncoderMode::from_tag(&tag.to_string()) else { return };
        let changed = m != tinhat_streamer::camera::camera_encoder_mode();
        tinhat_streamer::camera::set_camera_encoder_mode(m);
        self.as_mut().set_cam_encoder(QString::from(m.tag()));
        if changed {
            eprintln!("[call] camera encoder choice: {}", m.tag());
            self.as_mut().republish_camera_if_live();
        }
    }

    /// If the camera is LIVE, unpublish + re-publish it under the CURRENT (just-persisted)
    /// quality/simulcast options, then re-bind the self-view (registry insert + tile bounce,
    /// mirroring the set_camera re-point flow). NO-OP when the camera is off.
    fn republish_camera_if_live(self: Pin<&mut Self>) {
        if !*self.camera_on() {
            return;
        }
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let Some(call) = guard.as_mut() else { return };
            call.unpublish_camera().await;
            match call.publish_camera(None, true).await {
                Ok(ptr) => {
                    if ptr != 0 {
                        video_registry().lock().unwrap().insert(SELFVIEW_ID.to_string(), ptr);
                        let _ = qt.queue(|mut o| {
                            // Bounce the self-view tile so the QML delegate recreates
                            // and its attachVideo Timer re-binds the new "sink".
                            let cur = o.as_ref().video_tiles().to_string();
                            o.as_mut().set_video_tiles(QString::from(&strip_selfview(&cur)));
                            let cur2 = o.as_ref().video_tiles().to_string();
                            o.as_mut().set_video_tiles(QString::from(&inject_selfview(&cur2)));
                                            let g = *o.as_ref().selfview_gen();
                                            o.as_mut().set_selfview_gen(g.wrapping_add(1));
                            o.as_mut().set_status(QString::from("Camera quality applied"));
                        });
                    }
                }
                Err(e) => {
                    eprintln!("[call] camera quality re-apply failed: {e}");
                    let _ = qt.queue(move |mut o| {
                        o.as_mut().set_camera_on(false);
                        o.as_mut().set_status(QString::from(&format!("Camera restart failed: {e}")));
                    });
                }
            }
        });
    }

    /// Set + persist the incoming-video cap and re-signal every subscribed tile.
    pub fn apply_recv_quality(mut self: Pin<&mut Self>, mode: &QString) {
        let mode = mode.to_string();
        tinhat_streamer::call::set_recv_quality(&mode);
        let cur = tinhat_streamer::call::recv_quality();
        self.as_mut().set_recv_quality(QString::from(&cur));
    }

    /// Load the persisted incoming-video cap into the `recvQuality` qproperty.
    pub fn refresh_recv_quality(mut self: Pin<&mut Self>) {
        let cur = tinhat_streamer::call::recv_quality();
        self.as_mut().set_recv_quality(QString::from(&cur));
    }

    /// Per-tile in-app visibility -> SFU pause/resume for that tile. Cheap (a mutex poke
    /// + a runtime task); safe on the Qt GUI thread.
    pub fn set_tile_video_hidden(self: Pin<&mut Self>, id: &QString, hidden: bool) {
        tinhat_streamer::call::set_tile_video_hidden(&id.to_string(), hidden);
    }

    /// Manual per-tile receive-quality pick -> SFU layer request (see streamer).
    pub fn apply_tile_quality(self: Pin<&mut Self>, id: &QString, mode: &QString) {
        tinhat_streamer::call::set_tile_quality(&id.to_string(), &mode.to_string());
    }

    /// Current manual pick for the dropdown checkmark ("auto" when none).
    pub fn tile_quality(self: Pin<&mut Self>, id: &QString) -> QString {
        QString::from(&tinhat_streamer::call::tile_quality(&id.to_string()))
    }

    /// Per-tile rendered size -> SFU layer request (quantized in the streamer).
    pub fn set_tile_video_size(self: Pin<&mut Self>, id: &QString, w: u32, h: u32) {
        tinhat_streamer::call::set_tile_video_size(&id.to_string(), w, h);
    }

    pub fn relayout_tile_video(self: Pin<&mut Self>, id: &QString) {
        crate::video::relayout(&id.to_string());
    }

    /// #7 MUSIC: publish the "music" 2nd audio track from `url` into the active call. The
    /// 2nd-track infra (call.rs) no-ops when not in a call; here we also guard on `inCall`
    /// so the UI gives feedback. `url` may be an http(s) URL or a `file://` path (gst's
    /// uridecodebin fetches+decodes either).
    pub fn start_music(mut self: Pin<&mut Self>, url: &QString) {
        let url = url.to_string();
        if !*self.in_call() || url.trim().is_empty() {
            self.as_mut().set_status(QString::from("Join a call to play music"));
            return;
        }
        if watch_refuses() {
            self.as_mut().set_status(QString::from(WATCH_HINT));
            return;
        }
        self.as_mut().set_music_playing(true);
        self.as_mut().set_status(QString::from("Playing music…"));
        let qt = self.qt_thread();
        let starting = tinhat_streamer::music_starting(&tinhat_streamer::music_stops_now()); // 12.3.1: shown as sharing until this start ends
        crate::bridge::runtime().spawn(async move {
            let _starting = starting;
            if let Err(e) = tinhat_streamer::start_music(&url).await {
                eprintln!("[call] start_music failed: {e}");
                let _ = qt.queue(move |mut o| {
                    o.as_mut().set_music_playing(false);
                    o.as_mut().set_status(QString::from(&format!("Music failed: {e}")));
                });
            }
        });
    }

    /// #7 MUSIC: stop the music 2nd-track (unpublish). Idempotent.
    pub fn stop_music(mut self: Pin<&mut Self>) {
        self.as_mut().set_music_playing(false);
        if *self.in_call() {
            self.as_mut().set_status(QString::from("In call"));
        }
        tinhat_streamer::stop_music();
    }

    /// #7 MUSIC: reconcile `musicPlaying` with the streamer's live aux state. Clears the flag
    /// when a finite music file reached EOS and auto-unpublished (the streamer tore the slot
    /// down but nothing told the QObject). Only writes on a change, so the qproperty's changed
    /// signal doesn't fire every 120ms.
    pub fn own_pad_mics(&self) -> QString {
        QString::from(&serde_json::Value::from(own_pad_mics_now()).to_string())
    }

    pub fn refresh_music_state(mut self: Pin<&mut Self>) {
        // 12.3.1 (share_sound): read from the real publish state on every tick, BOTH ways. 12.3.0 only cleared the flag
        // when the slot was empty, and a replace empties it for a moment (old handle gone, new publish awaited): the
        // flag went false and stayed false while the new sound went out ("no audio", a button offering to start it).
        let live = tinhat_streamer::is_music_playing();
        let shown = tinhat_streamer::share_sound::sound_shown(live, tinhat_streamer::is_music_starting());
        if *self.music_playing() != shown {
            self.as_mut().set_music_playing(shown);
            if !shown && *self.in_call() {
                self.as_mut().set_status(QString::from("In call"));
            }
        }
        // 12.3.1: the sound's name follows what really goes out (a pick refused after it was saved leaves the old sound)
        if live && !tinhat_streamer::is_music_starting() {
            if let Some(src) = tinhat_streamer::music_live_source() {
                if src != self.music_source_name().to_string() {
                    self.as_mut().set_music_source_name(QString::from(&src));
                }
            }
        }
        // who the sound belongs to (the screen button's tip), from the live handle
        // (an owned start in flight counts as owned: the tip never says "keeps going" for the sound that ends with the share)
        let owned = tinhat_streamer::is_music_starting_owned() || (live && tinhat_streamer::is_music_owned());
        if *self.music_owned() != owned {
            self.as_mut().set_music_owned(owned);
        }
        // 12.3.1 (fail closed): a stopped sound share the call did not confirm: it is off here; say so
        use cxx_qt::CxxQtType;
        let rev = tinhat_streamer::aux_unconfirmed_rev();
        if rev != self.as_ref().rust().aux_unconfirmed_seen {
            self.as_mut().rust_mut().aux_unconfirmed_seen = rev;
            self.as_mut().set_status(QString::from(SOUND_NOT_CONFIRMED_STATUS));
        }
    }

    /// 12.3.1 (share_sound): a screen share ended (any path; before or after the streamer's teardown ran). Its own
    /// sound is going away with it, so the UI stops showing it at once; the person's own sound keeps going, and
    /// `soundNoticeRev` makes AppCore.qml say so in words with a "Stop sound" button.
    pub fn after_share_end(mut self: Pin<&mut Self>) {
        let live = tinhat_streamer::is_music_playing().then(|| {
            if tinhat_streamer::is_music_owned() {
                tinhat_streamer::share_sound::Owner::Screen
            } else {
                tinhat_streamer::share_sound::Owner::Own
            }
        });
        match tinhat_streamer::share_sound::on_screen_end(live) {
            tinhat_streamer::share_sound::OnEnd::Stop => {
                self.as_mut().set_music_playing(false);
                self.as_mut().set_music_owned(false);
            }
            tinhat_streamer::share_sound::OnEnd::KeepAndSay => {
                self.as_mut().set_music_playing(true);
                self.as_mut().set_music_owned(false);
                let r = *self.sound_notice_rev();
                self.as_mut().set_sound_notice_rev(r.wrapping_add(1));
            }
            tinhat_streamer::share_sound::OnEnd::Nothing => self.as_mut().set_music_owned(false),
        }
    }

    /// 12.3.1 (share_sound): the UI after the screen share started with the picker's sound (see start_owned_share_sound).
    fn after_share_sound_start(mut self: Pin<&mut Self>, sound: ShareSoundStart) {
        match sound {
            ShareSoundStart::Left => {}
            ShareSoundStart::Started(node) => {
                self.as_mut().set_music_source_name(QString::from(&node));
                self.as_mut().set_music_playing(true);
                self.as_mut().set_music_owned(true);
            }
            ShareSoundStart::Failed(e) => self.as_mut().set_status(QString::from(&format!("Audio share failed: {e}"))),
        }
    }

    /// 12.3.1 (share_sound): a sound picked in the share picker. While a screen share is live it is the share's own
    /// (decided with the call locked, so a stop can't slip in between); otherwise it is the person's (startMusicSource).
    pub fn start_share_sound(mut self: Pin<&mut Self>, node: &QString) {
        let clicked = tinhat_streamer::music_stops_now(); // (review D1) read before the share check that authorises it
        let node = node.to_string();
        if node.is_empty() {
            return; // "No audio" is chooseAudio's stopMusic
        }
        if !*self.sharing() || !*self.in_call() {
            // the picker's sound for a live share only: with the share gone (stopped, window closed) nothing starts
            eprintln!("[call] start_share_sound: no screen share live — not started");
            return;
        }
        if watch_refuses() {
            self.as_mut().set_status(QString::from(WATCH_HINT));
            return;
        }
        self.spawn_share_sound(node, clicked);
    }

    /// 12.3.1 (share_sound): a pick in the share popover while a screen share start is on its way. Before its video is
    /// out the pick replaces the pending one (the share takes the LAST pick; "" = none). Once its sound is starting,
    /// a stop voids that start (it opens no capture, publishes nothing that sounds) and the new pick, if any, starts
    /// in its place: what goes out is what is picked now. Decided under the pending lock, which the share's take holds
    /// too: a pick never falls between "pending" and "starting".
    pub fn pick_pending_share_sound(mut self: Pin<&mut Self>, node: &QString) -> bool {
        let clicked = tinhat_streamer::music_stops_now(); // (review D1) read before the state that authorises a start
        let node = node.to_string();
        let starting = {
            let mut p = pending_share().lock().unwrap();
            // 12.3.1 (release review 6b): only a share start of THIS call takes the pick: a press whose picker stayed
            // open across a Leave (and a join) belongs to the call it was pressed in, and never swallows a pick made here
            let here = tinhat_streamer::music_stops_now().session();
            if let Some(x) = p.as_mut().filter(|x| here.is_some() && x.since.session() == here) {
                x.audio = node.clone();
                // "No audio" also stops the sound going out now (12.3.0's chooseAudio stopMusic); only that stop is not
                // held against this start: the press's stops and call are kept, so any other stop keeps it void
                // (a sound live or still starting: what 12.3.0 showed as playing; the marks read first: a start stores
                // its handle before its mark drops, so one of the two reads sees it). Marked under the lock; the
                // sound's teardown runs after it is let go (it can wait on the pipeline).
                let stopped = node.is_empty() && (tinhat_streamer::is_music_starting() || tinhat_streamer::is_music_playing());
                if stopped {
                    tinhat_streamer::mark_music_stop_for_pick(&mut x.since);
                }
                drop(p);
                eprintln!("[call] share: a pick while the share starts — it goes out instead ({})", if node.is_empty() { "no audio" } else { node.as_str() });
                if stopped {
                    tinhat_streamer::teardown_music_after_pick();
                    self.as_mut().set_music_playing(false);
                }
                return true;
            }
            tinhat_streamer::is_music_starting_owned()
        };
        if !starting {
            return false;
        }
        eprintln!("[call] share: a pick while the share's sound starts — that start is void, the pick replaces it");
        // (review D1) moved from: self.as_mut().stop_music() + a snapshot after it in spawn_share_sound: the click's
        // snapshot is moved past THIS stop only, so a share that ended since the click keeps the pick void
        let mut since = clicked;
        tinhat_streamer::mark_music_stop_for_pick(&mut since);
        tinhat_streamer::teardown_music_after_pick();
        self.as_mut().set_music_playing(false);
        if !node.is_empty() {
            self.spawn_share_sound(node, since);
        }
        true
    }

    /// 12.3.1 (release review #6a): a pick in the share popover. The popover only records the choice; what the pick does
    /// is decided here from the REAL state at the click (share_sound::on_pick), never from the UI's copy of it, which
    /// follows on the next UI tick: a share start of this call on its way or the share's own sound still starting
    /// (both read under the pending lock: pick_pending_share_sound), else a sound starting or going out (the marks read
    /// before the live slot: a start stores its handle before its mark drops). "No audio" stops it; another sound
    /// replaces it, its owner decided with the call locked; with nothing going out a pick is a choice only.
    pub fn choose_share_sound(mut self: Pin<&mut Self>, node: &QString) {
        // (review D1) the stops at the click, read BEFORE the state that authorises a start: a share that ends by itself
        // from here on counts against this pick
        let clicked = tinhat_streamer::music_stops_now();
        if !*self.in_call() {
            return;
        }
        if self.as_mut().pick_pending_share_sound(node) {
            return; // OnPick::Pending / OnPick::ReplaceStart, decided under the pending lock
        }
        let node = node.to_string();
        let going_out = tinhat_streamer::is_music_starting() || tinhat_streamer::is_music_playing();
        match tinhat_streamer::share_sound::on_pick(false, false, going_out, &node) {
            tinhat_streamer::share_sound::OnPick::Stop => {
                eprintln!("[call] share popover: No audio — the sound going out stops");
                self.as_mut().stop_music();
            }
            tinhat_streamer::share_sound::OnPick::Replace => {
                if watch_refuses() {
                    self.as_mut().set_status(QString::from(WATCH_HINT));
                    return;
                }
                eprintln!("[call] share popover: {node} replaces the sound going out");
                self.spawn_pick_sound(node, clicked);
            }
            tinhat_streamer::share_sound::OnPick::ChoiceOnly
            | tinhat_streamer::share_sound::OnPick::Pending
            | tinhat_streamer::share_sound::OnPick::ReplaceStart => {}
        }
    }

    /// 12.3.1 (release review #6a): a pick that replaces the sound starting or going out. Every start still on its way is
    /// void and the sound going out ends first (one stop: no older start can store after it), then the pick starts. Its
    /// owner is decided with the call locked: the screen share's while one is live, else the person's.
    fn spawn_pick_sound(self: Pin<&mut Self>, node: String, clicked: tinhat_streamer::MusicSince) {
        // (release review i) every older start is void from the click; the sound going out is torn down first thing in
        // the worker below, so the UI thread never waits for a capture's stop. (Review D1) `since` = the click's
        // snapshot moved past this stop only: a stop since the click (a share ending by itself) still counts.
        let mut since = clicked;
        let token = tinhat_streamer::void_music_starts_for_pick(&mut since);
        let qt = self.qt_thread();
        let starting = tinhat_streamer::music_starting(&since); // shown as sharing until this start ends (or is void)
        crate::bridge::runtime().spawn(async move {
            let _starting = starting;
            let _ = tokio::task::spawn_blocking(move || tinhat_streamer::teardown_music_for_pick(&token)).await;
            let cell = current_call();
            let guard = cell.lock().await;
            if guard.is_none() {
                return; // left meanwhile: nothing starts
            }
            let live = guard.as_ref().is_some_and(|c| c.is_sharing());
            // (release review i) the screen share it was picked for ended before this ran: nothing starts (not as the
            // person's own sound, after the person stopped sharing)
            let Some(owner) = tinhat_streamer::share_sound::pick_starts(live, since.screen_stopped_since()) else {
                eprintln!("[call] share popover: the screen share ended before the picked sound started — not started");
                return;
            };
            drop(guard); // the call is let go before the start (a Leave is never held up by it; `since` voids it)
            let r = tinhat_streamer::start_music_source_since(Some(node.clone()), owner, since).await;
            let _ = qt.queue(move |mut o| match r {
                Ok(()) => {
                    o.as_mut().set_music_source_name(QString::from(&node));
                    o.as_mut().set_music_playing(true);
                    o.as_mut().set_music_owned(owner == tinhat_streamer::share_sound::Owner::Screen);
                }
                Err(e) => {
                    eprintln!("[call] share popover: the picked sound did not start: {e}");
                    o.as_mut().set_status(QString::from(&format!("Audio share failed: {e}")));
                }
            });
        });
    }

    /// 12.3.1: start_share_sound's start (the screen share's liveness decided with the call locked), also for a pick
    /// that replaces a share's sound still starting ([`Self::pick_pending_share_sound`]).
    fn spawn_share_sound(self: Pin<&mut Self>, node: String, since: tinhat_streamer::MusicSince) {
        // `since` = the click's stops (review D1: read before the state that authorised it): a Stop (sound or screen)
        // from the click on voids the pick
        let qt = self.qt_thread();
        let starting = tinhat_streamer::music_starting_owned(&since); // shown as sharing (owned) until this start ends (or is void)
        crate::bridge::runtime().spawn(async move {
            let _starting = starting;
            let cell = current_call();
            let guard = cell.lock().await;
            let live = guard.as_ref().is_some_and(|c| c.is_sharing());
            if !live {
                // the share ended while this waited for the call: its sound doesn't start (not as the person's either)
                eprintln!("[call] start_share_sound: the screen share ended meanwhile — not started");
                return;
            }
            let owner = tinhat_streamer::share_sound::owner_for_pick(live);
            drop(guard); // 12.3.1: the call is let go before the start (a Leave is never held up by it; `since` voids it)
            let r = tinhat_streamer::start_music_source_since(Some(node.clone()), owner, since).await;
            let _ = qt.queue(move |mut o| match r {
                Ok(()) => {
                    o.as_mut().set_music_source_name(QString::from(&node));
                    o.as_mut().set_music_playing(true);
                    o.as_mut().set_music_owned(owner == tinhat_streamer::share_sound::Owner::Screen);
                }
                Err(e) => {
                    eprintln!("[call] start_share_sound failed: {e}");
                    o.as_mut().set_status(QString::from(&format!("Audio share failed: {e}")));
                }
            });
        });
    }

    /// #B: poll the streamer's live audio levels into `audioLevels` (JSON) + `micLevel`.
    /// Folds the existing mic/playback per-frame peaks the streamer already stashes; no
    /// pipeline change. Only writes on a change so the changed-signals stay quiet when idle
    /// (cf. refresh_music_state). Cheap mutex peeks; called from QML's 120ms mirror.
    pub fn refresh_audio_levels(mut self: Pin<&mut Self>) {
        // Echo cancellation can die mid-call on one transient pactl failure (a field report):
        // the module goes, playback returns to the raw device, the toggle still reads ON,
        // and everyone ELSE starts hearing the echo. Nothing used to retry, so a blip cost
        // the rest of the call. Retry from this existing tick, throttled — each attempt
        // shells out to pactl, so 8x/sec would be absurd; every ~5s is invisible to the user
        // and recovers long before a conversation is ruined.
        if *self.in_call() {
            use std::sync::atomic::{AtomicU64, Ordering};
            static LAST_TRY: AtomicU64 = AtomicU64::new(0);
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let last = LAST_TRY.load(Ordering::Relaxed);
            if now.saturating_sub(last) >= 5 {
                LAST_TRY.store(now, Ordering::Relaxed);
                // 10.5.2 (Astra release review #3): the retry re-plans the echo reference (where the call
                // plays, the default sink, headset or not: bounded pactl round-trips, up to 2 s each on a
                // stuck sound server), so it runs on a worker thread, never this GUI tick. One at a time;
                // the flag clears even if the retry panics. The settings mirror below picks the result up
                // on a later tick.
                use std::sync::atomic::AtomicBool;
                static RETRY_IN_FLIGHT: AtomicBool = AtomicBool::new(false);
                struct Done;
                impl Drop for Done {
                    fn drop(&mut self) {
                        RETRY_IN_FLIGHT.store(false, Ordering::Release);
                    }
                }
                if !RETRY_IN_FLIGHT.swap(true, Ordering::AcqRel) {
                    let spawned = std::thread::Builder::new().name("aec-retry".into()).spawn(|| {
                        let _done = Done;
                        tinhat_streamer::aec_retry_if_degraded();
                    });
                    if spawned.is_err() {
                        RETRY_IN_FLIGHT.store(false, Ordering::Release);
                    }
                }
            }
        }
        // Mirror canceller health for the settings pane. Only written on a change so
        // the qproperty's changed-signal stays quiet on the 120ms tick.
        let ec_bad = tinhat_streamer::aec_degraded();
        if *self.ec_degraded() != ec_bad {
            self.as_mut().set_ec_degraded(ec_bad);
        }
        // 0.8.31: the measured state of the canceller for the settings pane.
        let note = QString::from(tinhat_streamer::aec_status_note().as_str());
        if *self.ec_note() != note {
            self.as_mut().set_ec_note(note);
        }
        // Device health (0.8.25): a mic delivering only silence / no usable output device.
        // Change-only writes, like the rest of this tick.
        let silent = tinhat_streamer::mic_silent();
        if *self.mic_silent() != silent {
            self.as_mut().set_mic_silent(silent);
        }
        let no_out = tinhat_streamer::output_missing();
        if *self.output_missing() != no_out {
            self.as_mut().set_output_missing(no_out);
        }
        let nc_ok = tinhat_streamer::noise_cancel_available();
        if *self.nc_available() != nc_ok {
            self.as_mut().set_nc_available(nc_ok);
        }
        let levels = tinhat_streamer::audio_levels_json();
        if self.audio_levels().to_string() != levels {
            self.as_mut().set_audio_levels(QString::from(&levels));
        }
        // Format the mic RMS to a short fixed string so the change-check doesn't fire on
        // imperceptible float jitter every tick (3 decimals ≈ the bars' visual resolution).
        let mic = format!("{:.3}", tinhat_streamer::mic_level());
        if self.mic_level().to_string() != mic {
            self.as_mut().set_mic_level(QString::from(&mic));
        }
        // PRE-denoise mic RMS for the noise-cancel before/after meter (equals mic_level when
        // denoise is off / no monitor is running — i.e. nothing to compare).
        let micpre = format!("{:.3}", tinhat_streamer::mic_level_pre());
        if self.mic_level_pre().to_string() != micpre {
            self.as_mut().set_mic_level_pre(QString::from(&micpre));
        }
        // Speaker (output sink) RMS for the settings Audio-pane meter (0 when no output
        // monitor is running). Same 3-decimal change-guard as the mic levels.
        let out = format!("{:.3}", tinhat_streamer::output_level());
        if self.output_level().to_string() != out {
            self.as_mut().set_output_level(QString::from(&out));
        }
        // SFU active-speaker list (voice overlay / speaking rings). Piggybacks this poll:
        // the JSON only changes on real speaking transitions, so the guard stays quiet.
        let spk = tinhat_streamer::speakers_json();
        if self.speakers().to_string() != spk {
            self.as_mut().set_speakers(QString::from(&spk));
        }
        // Outgoing stream health (screen/camera/mic publisher stats). Also piggybacked:
        // the writers refresh every 3s, so this 120ms poll's change-guard fires ~1/3s max.
        let ps = tinhat_streamer::publish_stats_json();
        if self.publish_stats().to_string() != ps {
            self.as_mut().set_publish_stats(QString::from(&ps));
        }
        // 10.5: "can they hear me?" — the streamer rebuilds it 4x/s, so this guard fires at most that often.
        let hj = tinhat_streamer::hear_json();
        if self.hear_json().to_string() != hj {
            self.as_mut().set_hear_json(QString::from(&hj));
        }
        // 11.3 same room: rebuilt only on a change (link, ask, holder, speakers), so the guard is quiet.
        let sj = tinhat_streamer::same_room_json();
        if self.same_room_json().to_string() != sj {
            self.as_mut().set_same_room_json(QString::from(&sj));
        }
    }

    // ── 11.3 same room ─────────────────────────────────────────────────────────────────
    pub fn same_room_link(self: Pin<&mut Self>, target: &QString) -> QString {
        match tinhat_streamer::same_room_link(&target.to_string()) {
            Ok(()) => QString::default(),
            Err(e) => QString::from(e.as_str()),
        }
    }
    pub fn same_room_unlink(self: Pin<&mut Self>) {
        tinhat_streamer::same_room_unlink();
    }
    pub fn same_room_cancel(self: Pin<&mut Self>) {
        tinhat_streamer::same_room_cancel();
    }
    pub fn same_room_answer(self: Pin<&mut Self>, yes: bool) {
        tinhat_streamer::same_room_answer(yes);
    }
    pub fn same_room_hear_through(self: Pin<&mut Self>, on_this_device: bool) {
        tinhat_streamer::same_room_hear_through(on_this_device);
    }
    pub fn same_room_forget(self: Pin<&mut Self>, mxid: &QString) {
        tinhat_streamer::same_room_forget_pair(&mxid.to_string());
    }
    pub fn same_room_pairs_json(self: Pin<&mut Self>) -> QString {
        QString::from(&tinhat_streamer::same_room_pairs_json())
    }
    pub fn apply_same_room_auto(mut self: Pin<&mut Self>, on: bool) {
        set_same_room_auto_pref(on);
        tinhat_streamer::same_room_set_auto(on);
        self.as_mut().set_same_room_auto(on);
    }

    pub fn confirm_call_host(mut self: Pin<&mut Self>, room_id: &QString, service_url: &QString, always: bool) {
        let (room, url) = (room_id.to_string(), service_url.to_string());
        self.as_mut().set_call_host_prompt(QString::default());
        let Ok(norm) = crate::callrules::normalize_focus_url(&url) else { return };
        host_approvals().lock().unwrap().insert((room.clone(), norm.clone()));
        let host = crate::callrules::host_of(&norm);
        eprintln!("[call-host] user chose {} host={host}", if always { "always" } else { "join" });
        if !always {
            let d = watch_ledger().resume(&room); // the current episode, in its own mode
            self.as_mut().run_watch_decision(d, "call-host go-ahead");
            return;
        }
        let qt = self.qt_thread();
        let gen = join_gen().load(std::sync::atomic::Ordering::SeqCst); // a leave / join / cancel meanwhile voids this
        crate::bridge::runtime().spawn(async move {
            let mut hosts = None;
            if let Some(c) = crate::session::client() {
                if let Err(e) = crate::rtc::set_call_host(&c, &host, true).await {
                    eprintln!("[call-host] couldn't save {host} as trusted: {e} — joining this once");
                }
                hosts = Some(serde_json::to_string(&crate::rtc::call_hosts(&c).await).unwrap_or_else(|_| "[]".into()));
            }
            let _ = qt.queue(move |mut o| {
                if let Some(h) = hosts {
                    o.as_mut().set_call_hosts_json(QString::from(&h));
                }
                if join_gen_stale(gen) {
                    eprintln!("[call-host] the join was left or replaced while saving the host — not joining");
                    return;
                }
                let d = watch_ledger().resume(&room); // the current episode, in its own mode
                o.as_mut().run_watch_decision(d, "call-host go-ahead");
            });
        });
    }

    pub fn cancel_call_host(mut self: Pin<&mut Self>) {
        eprintln!("[call-host] user cancelled — nothing requested");
        join_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst); // voids an "Always trust" still saving
        self.as_mut().set_call_host_prompt(QString::default());
        *join_target().lock().unwrap() = None;
    }

    pub fn refresh_call_hosts(self: Pin<&mut Self>) {
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let Some(c) = crate::session::client() else { return };
            let h = serde_json::to_string(&crate::rtc::call_hosts(&c).await).unwrap_or_else(|_| "[]".into());
            let _ = qt.queue(move |mut o| o.as_mut().set_call_hosts_json(QString::from(&h)));
        });
    }

    pub fn remove_call_host(self: Pin<&mut Self>, host: &QString) {
        let host = host.to_string();
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let Some(c) = crate::session::client() else { return };
            if let Err(e) = crate::rtc::set_call_host(&c, &host, false).await {
                eprintln!("[call-host] couldn't remove {host}: {e}");
            }
            let h = serde_json::to_string(&crate::rtc::call_hosts(&c).await).unwrap_or_else(|_| "[]".into());
            let _ = qt.queue(move |mut o| o.as_mut().set_call_hosts_json(QString::from(&h)));
        });
    }

    pub fn fix_system_level(self: Pin<&mut Self>, output: bool) {
        crate::bridge::runtime().spawn(async move {
            let _ = tokio::task::spawn_blocking(move || tinhat_streamer::hear_fix_system_level(output)).await;
        });
    }

    pub fn reconnect_mic(mut self: Pin<&mut Self>) {
        let (was_muted, mic_gen0) = (*self.mic_muted(), mic_gen()); // R2: the newest mic write wins (mic_muted_at_lock)
        self.as_mut().set_status(QString::from("Reconnecting your mic…"));
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let was_muted = mic_muted_at_lock(was_muted, mic_gen0);
            let Some(call) = guard.as_mut() else { return };
            let r = match tokio::time::timeout(std::time::Duration::from_secs(8), async {
                if call.has_mic() {
                    call.republish_mic(was_muted).await
                } else {
                    call.ensure_mic().await.map(|_| ())
                }
            })
            .await
            {
                Ok(Ok(())) => Ok(()),
                Ok(Err(e)) => Err(format!("{e:#}")),
                Err(_) => Err("took over 8 s".to_string()),
            };
            let msg = match r {
                Ok(()) => "Mic reconnected".to_string(),
                Err(e) => {
                    eprintln!("[call] reconnect mic (from the pill) failed: {e}");
                    "Couldn't reconnect the mic — the app keeps trying".to_string()
                }
            };
            let _ = qt.queue(move |mut o| o.as_mut().set_status(QString::from(&msg)));
        });
    }

    pub fn heal_peer_audio(self: Pin<&mut Self>, identity: &QString) {
        let id = identity.to_string();
        eprintln!("[call] repair requested for what we hear from {id}");
        tinhat_streamer::hear_request_heal(&id);
    }

    pub fn add_ec_output(mut self: Pin<&mut Self>, node: &QString) {
        let list = tinhat_streamer::call::aec_ref_outputs_with(&node.to_string());
        let json = serde_json::to_string(&list).unwrap_or_else(|_| "[]".into());
        self.as_mut().apply_ec_outputs(&QString::from(&json));
    }

    /// Apply the event drain's authoritative `desired_video_tiles` to `videoTiles` if it
    /// differs. Decouples the QML model from the one-shot tile-create queue closures: if a
    /// closure is ever dropped, the next poll still publishes the tile so its delegate +
    /// attach Timer appear and attach_video lazily builds the pipeline. Empty desired
    /// (no active call) is skipped so this never clobbers state outside a call.
    pub fn refresh_video_tiles(mut self: Pin<&mut Self>) {
        let want = desired_tiles_for_poll(); // (screen share P3: folded again when the companions changed)
        if !want.is_empty() && self.video_tiles().to_string() != want {
            self.as_mut().set_video_tiles(QString::from(&want));
        }
        self.as_mut().maybe_rescan_peers();
    }

    // ── RBAC: call moderation (docs/RBAC.md §5.4) ──────────────────────────────────

    pub fn server_mute(self: Pin<&mut Self>, identity: &QString) -> QString {
        self.moderate("mute", &identity.to_string())
    }

    pub fn server_unmute(self: Pin<&mut Self>, identity: &QString) -> QString {
        self.moderate("unmute", &identity.to_string())
    }

    pub fn disconnect_participant(self: Pin<&mut Self>, identity: &QString) -> QString {
        self.moderate("disconnect", &identity.to_string())
    }

    pub fn refresh_call_perms(self: Pin<&mut Self>) {
        let room_id = if *self.in_call() { self.room_id().to_string() } else { String::new() };
        let qt = self.qt_thread();
        let gen = asks_gen();
        crate::bridge::runtime().spawn(async move {
            let (json, can) = compute_call_perms(&room_id).await;
            can_moderate_flag().store(can, std::sync::atomic::Ordering::Relaxed);
            let qt2 = qt.clone();
            let _ = qt.queue(move |mut o| o.as_mut().apply_call_perms(&json, can));
            recheck_unmute_hands(qt2, room_id, can, gen).await; // 12.1.17: hands I may no longer answer go down
        });
    }

    /// Set callPermsJson / canModerateCall (quiet when unchanged) + the async mirror.
    fn apply_call_perms(mut self: Pin<&mut Self>, json: &str, can_moderate: bool) {
        can_moderate_flag().store(can_moderate, std::sync::atomic::Ordering::Relaxed);
        if self.call_perms_json().to_string() != json {
            self.as_mut().set_call_perms_json(QString::from(json));
        }
        if *self.can_moderate_call() != can_moderate {
            self.as_mut().set_can_moderate_call(can_moderate);
        }
    }

    /// 12.1.17: a toast's button (Undo / Unmute): unmute `target`, but only in the call the toast came from.
    /// Stage B: and only while the mutes it was made for (`revs`) are unchanged — an old toast never lifts a newer
    /// mute (the review's #2). A stale press does nothing but say why (QML shows the returned text).
    pub fn unmute_from_toast(self: Pin<&mut Self>, target: &QString, gen: &QString, revs: &QString) -> QString {
        let target = target.to_string();
        let live = *self.in_call() && asks_gen().to_string() == gen.to_string() && asks_gen() != NO_CALL;
        let verdict = toast_verdict_now(live, &revs.to_string(), &unmute_scope(&target));
        if verdict != "act" {
            eprintln!("[moderation] toast press for {target} ignored: {verdict}");
            return QString::from(&crate::unmuteask::stale_text(verdict, &person_label(&target)));
        }
        self.moderate_guarded("unmute", &target, Some(revs.to_string()))
    }

    /// 12.1.17: the queued toasts whose button unmutes someone, oldest first (JSON list); empties the queue.
    pub fn take_unmute_toasts(self: Pin<&mut Self>) -> QString {
        let v = std::mem::take(&mut unmute_asks().lock().unwrap().toasts);
        QString::from(&serde_json::Value::Array(v).to_string())
    }

    pub fn ask_to_unmute(self: Pin<&mut Self>) -> QString {
        if !*self.in_call() {
            return QString::from("You're not in a call");
        }
        if !*self.server_muted() {
            return QString::from("Your mic isn't muted by a moderator");
        }
        let now = wall_ms();
        {
            let mut u = unmute_asks().lock().unwrap();
            let left = crate::unmuteask::cooldown_left(u.last_ask_ms, now);
            if left > 0 {
                return QString::from(&crate::unmuteask::ask_label(left));
            }
            u.last_ask_ms = Some(now);
        }
        let qt = self.qt_thread();
        let gen = asks_gen();
        crate::bridge::runtime().spawn(async move {
            // (a call that ended before this ran sends nothing; only the ask that owns the cooldown reports or frees it)
            let owns = || {
                let u = unmute_asks().lock().unwrap();
                u.gen == gen && u.last_ask_ms == Some(now)
            };
            if !owns() {
                return;
            }
            match tinhat_streamer::publish_unmute_ask().await {
                Ok(()) => {
                    if owns() {
                        let _ = qt.queue(move |mut o| {
                            if asks_gen() == gen {
                                o.as_mut().set_status(QString::from(&crate::unmuteask::words("askSent", "")));
                            }
                        });
                    }
                }
                Err(e) => {
                    {
                        let mut u = unmute_asks().lock().unwrap();
                        if u.gen != gen || u.last_ask_ms != Some(now) {
                            return;
                        }
                        u.last_ask_ms = None; // nothing went out: the button works again
                    }
                    let text = format!("Couldn't ask to be unmuted: {e}");
                    let _ = qt.queue(move |mut o| {
                        if asks_gen() == gen {
                            o.as_mut().report_error(&text);
                        }
                    });
                }
            }
        });
        QString::default()
    }

    pub fn unmute_ask_label(&self) -> QString {
        QString::from(&crate::unmuteask::ask_label(self.unmute_ask_cooldown() as i64))
    }

    pub fn unmute_ask_cooldown(&self) -> i32 {
        crate::unmuteask::cooldown_left(unmute_asks().lock().unwrap().last_ask_ms, wall_ms()) as i32
    }

    /// `lastError` + `errorRev` (QML toasts on the rev, so the same text twice still shows).
    fn report_error(mut self: Pin<&mut Self>, text: &str) {
        self.as_mut().set_last_error(QString::from(text));
        let r = *self.error_rev();
        self.as_mut().set_error_rev(r.wrapping_add(1));
    }

    /// Call over (leave / terminal disconnect): the per-call moderation view goes back to
    /// "not in a call". `removedBy` deliberately survives until the next join (the banner).
    fn clear_moderation_view(mut self: Pin<&mut Self>) {
        *unmute_asks().lock().unwrap() = UnmuteAsks::new(NO_CALL); // 12.1.17: hands, toasts and my cooldown are per call
        self.as_mut().set_unmute_asks_json(QString::default());
        self.as_mut().set_server_muted(false);
        self.as_mut().set_server_muted_by(QString::default());
        self.as_mut().apply_call_perms("{}", false);
    }

    /// Shared front half of the three invokables: fast local checks (a human message back
    /// to QML), then the async packet → POST → state flow in `moderate_async`.
    fn moderate(self: Pin<&mut Self>, action: &'static str, target: &str) -> QString {
        self.moderate_guarded(action, target, None)
    }

    /// [`Self::moderate`] for a toast's unmute: `guard` = the revisions the toast kept, checked again right before the
    /// request goes out (moderate_async).
    fn moderate_guarded(self: Pin<&mut Self>, action: &'static str, target: &str, guard: Option<String>) -> QString {
        if !*self.in_call() {
            return QString::from("You're not in a call");
        }
        if !*self.can_moderate_call() {
            return QString::from("You can't moderate calls in this space");
        }
        let Some(target) = tinhat_streamer::resolve_call_participant(target) else {
            // Gone from the call server: say they left the room when that's why (left_words.rs; e.g. they went while
            // the Disconnect confirmation was open) — the room's member store is async, so the answer comes as an error.
            let mxid = mxid_of(target);
            let room_id = self.room_id().to_string();
            let qt = self.qt_thread();
            crate::bridge::runtime().spawn(async move {
                let mut text = "They're not in the call".to_string();
                if let (Some(client), Ok(rid), Ok(uid)) =
                    (crate::session::client(), matrix_sdk::ruma::RoomId::parse(&room_id), matrix_sdk::ruma::UserId::parse(&mxid))
                {
                    if let Some(room) = client.get_room(&rid) {
                        if let Ok(Some(m)) = room.get_member_no_sync(&uid).await {
                            let who = m.display_name().map(str::to_owned).unwrap_or_else(|| mxid.clone());
                            if let Some(t) = crate::left_words::gone_text(crate::left_words::LeftScope::Call, &who, Some(m.membership().as_str()), false) {
                                text = t;
                            }
                        }
                    }
                }
                let _ = qt.queue(move |mut o| o.as_mut().report_error(&text));
            });
            return QString::from("");
        };
        let me_mxid = crate::session::client().and_then(|c| c.user_id().map(|u| u.to_string())).unwrap_or_default();
        if mxid_of(&target) == me_mxid {
            return QString::from(if action == "disconnect" {
                "You can't disconnect yourself — hang up instead"
            } else {
                "You can't server-mute yourself"
            });
        }
        let room_id = self.room_id().to_string();
        let qt = self.qt_thread();
        eprintln!("[moderation] {action} {target} requested");
        let gen = asks_gen(); // 12.1.17: the call this request belongs to (its Undo acts only there)
        crate::bridge::runtime().spawn(async move { moderate_async(qt, room_id, action, target, true, gen, guard).await });
        QString::default()
    }

    /// Every ~5s while in a call, re-read the room's call memberships and note
    /// whether a browser / Element X client is among them. On the flip to "yes" while
    /// an AV1 share is live, re-publish the share as H.264 (same portal cast, no
    /// re-prompt) — otherwise the newcomer sees nothing and their PLI storm degrades
    /// the share for everyone else too. Cheap: one state-store read, no network. Rides
    /// the QML tick that already calls refresh_video_tiles only while in a call.
    fn maybe_rescan_peers(self: Pin<&mut Self>) {
        use std::time::{Duration, Instant};
        static LAST: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
        {
            let mut last = LAST.lock().unwrap();
            if last.map(|t| t.elapsed() < Duration::from_secs(5)).unwrap_or(false) {
                return;
            }
            *last = Some(Instant::now());
        }
        let room_id = self.room_id().to_string();
        if room_id.is_empty() {
            return;
        }
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let Some(client) = crate::session::client() else { return };
            let Ok(rid) = matrix_sdk::ruma::RoomId::parse(&room_id) else { return };
            let Some(room) = client.get_room(&rid) else { return };
            refresh_call_companions(&room).await; // a companion's main came or went (fold / unfold)
            let others = crate::rtc::non_native_call_members(&room).await;
            let present = !others.is_empty();
            if !tinhat_streamer::call::set_browser_peers_present(present) {
                return; // unchanged
            }
            eprintln!("[call] non-native peers in call: {present} {others:?}");
            if !present {
                return; // back to native-only: the NEXT share may use AV1 again; don't churn a live one
            }
            let cell = current_call();
            let mut guard = cell.lock().await;
            let Some(call) = guard.as_mut() else { return };
            if !call.screenshare_is_av1() {
                return;
            }
            eprintln!("[call] browser viewer joined during an AV1 share -> re-publishing as H.264");
            match call.restart_screenshare().await {
                Ok(()) => {
                    let _ = qt.queue(|mut o| {
                        o.as_mut().set_status(QString::from("Sharing screen (H.264 — a browser viewer joined)"))
                    });
                }
                Err(e) => {
                    eprintln!("[call] share codec re-publish failed: {e}");
                    let _ = qt.queue(move |mut o| {
                        o.as_mut().set_sharing(false);
                        o.as_mut().set_status(QString::from(&format!("Share restart failed: {e}")));
                        o.as_mut().after_share_end(); // 12.3.1
                    });
                }
            }
        });
    }

    /// #7 RNNoise: set + persist the mic denoise toggle, mirror it into `micDenoise`, and
    /// (if in a call) rebuild the live mic capture pipeline so it applies immediately. When
    /// OFF the mic string is byte-identical to today — the element is simply not inserted.
    pub fn apply_mic_denoise(mut self: Pin<&mut Self>, on: bool) {
        tinhat_streamer::set_mic_denoise(on);
        self.as_mut().set_mic_denoise(on);
        // Rebuild the mic ONLY on this explicit toggle (never silently elsewhere). Preserve mute.
        let (was_muted, mic_gen0) = (*self.mic_muted(), mic_gen()); // R2: the newest mic write wins (mic_muted_at_lock)
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let was_muted = mic_muted_at_lock(was_muted, mic_gen0);
            if let Some(call) = guard.as_mut() {
                if let Err(e) = call.restart_mic() {
                    eprintln!("[call] mic denoise restart failed: {e}");
                }
                call.set_mic_muted(was_muted);
            }
        });
    }

    /// Echo cancellation: persist + mirror the toggle, then apply it to the live call
    /// (module load/unload + sink re-point + capture rebuild). Mute is preserved across
    /// the rebuild, same as set_input.
    pub fn apply_mic_aec(mut self: Pin<&mut Self>, on: bool) {
        tinhat_streamer::set_aec_enabled(on);
        self.as_mut().set_mic_aec(on);
        let (was_muted, mic_gen0) = (*self.mic_muted(), mic_gen()); // R2: the newest mic write wins (mic_muted_at_lock)
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let was_muted = mic_muted_at_lock(was_muted, mic_gen0);
            if let Some(call) = guard.as_mut() {
                if let Err(e) = call.apply_aec() {
                    eprintln!("[aec] live apply failed: {e}");
                }
                call.set_mic_muted(was_muted);
            }
        });
    }

    /// 0.8.33: the speaker outputs the canceller listens to (Settings › Audio › Speaker outputs).
    /// Persist + mirror, then rebind the reference live (apply_aec ends in a mic rebuild that
    /// carries the new reference branch; mute is preserved like every other rebuild).
    pub fn apply_ec_outputs(mut self: Pin<&mut Self>, json: &QString) {
        let list: Vec<String> = serde_json::from_str(&json.to_string()).unwrap_or_default();
        tinhat_streamer::set_aec_ref_outputs(&list);
        let back = serde_json::to_string(&tinhat_streamer::aec_ref_outputs()).unwrap_or_else(|_| "[]".into());
        self.as_mut().set_ec_outputs(QString::from(&back));
        eprintln!(
            "[aec] speaker outputs for the echo reference -> {}",
            if list.is_empty() { "the output Tin Hat plays to".to_string() } else { list.join(", ") }
        );
        let (was_muted, mic_gen0) = (*self.mic_muted(), mic_gen()); // R2: the newest mic write wins (mic_muted_at_lock)
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let was_muted = mic_muted_at_lock(was_muted, mic_gen0);
            if let Some(call) = guard.as_mut() {
                if tinhat_streamer::aec_enabled() {
                    if let Err(e) = call.apply_aec() {
                        eprintln!("[aec] reference rebind failed: {e}");
                    }
                    call.set_mic_muted(was_muted);
                }
            }
        });
    }

    /// Mirror the persisted echo-cancellation toggle into `micAec` for QML.
    pub fn refresh_mic_aec(mut self: Pin<&mut Self>) {
        let on = tinhat_streamer::aec_enabled();
        self.as_mut().set_mic_aec(on);
        let outs = serde_json::to_string(&tinhat_streamer::aec_ref_outputs()).unwrap_or_else(|_| "[]".into());
        if self.ec_outputs().to_string() != outs {
            self.as_mut().set_ec_outputs(QString::from(&outs));
        }
        let engine = tinhat_streamer::aec_tier_name();
        if self.aec_engine().to_string() != engine {
            self.as_mut().set_aec_engine(QString::from(engine));
        }
    }

    pub fn refresh_mic_denoise(mut self: Pin<&mut Self>) {
        let on = tinhat_streamer::mic_denoise();
        self.as_mut().set_mic_denoise(on);
    }

    /// Auto-gain-control: persist + mirror into `micAgc`, then re-publish the live mic so
    /// it applies mid-call. The gain stage users actually hear is the AEC module's
    /// webrtc.gain_control (the NativeAudioSource APM option is inert on the fast path —
    /// see publish_mic_muted): the re-publish runs aec_start(), whose binding fingerprint
    /// includes the AGC flag, so the module reloads with the new gain setting and the
    /// playback sinks are re-pointed onto the recreated reference sink.
    pub fn apply_mic_agc(mut self: Pin<&mut Self>, on: bool) {
        let was_muted = *self.mic_muted();
        tinhat_streamer::set_mic_agc(on);
        self.as_mut().set_mic_agc(on);
        republish_live_mic(was_muted);
    }

    /// libwebrtc noise-suppression: persist + mirror into `micNs`, then re-publish the live mic.
    pub fn apply_mic_ns_mode(mut self: Pin<&mut Self>, mode: &QString) {
        let Some(m) = tinhat_streamer::NsMode::parse(&mode.to_string()) else {
            eprintln!("[call] ignoring unknown noise-suppression mode {:?}", mode.to_string());
            return;
        };
        let prev = tinhat_streamer::mic_ns_mode();
        tinhat_streamer::set_mic_ns_mode(m);
        self.as_mut().set_mic_ns_mode(QString::from(m.as_str()));
        self.as_mut().set_mic_denoise(m == tinhat_streamer::NsMode::Strong);
        eprintln!("[call] noise suppression -> {}", m.as_str());
        // Standard and Strong are both levels of the one WebRTC stage in the capture
        // pipeline (0.8.29): rebuild it in place, preserving mute (same as apply_mic_denoise).
        // 0.8.29: if the rebuild fails on EVERY chain, the user's remedy for bad
        // audio must not leave them silent with a setting that cannot be applied — revert
        // the persisted mode and say so (before: one eprintln, mode stuck, mic dead).
        let (was_muted, mic_gen0) = (*self.mic_muted(), mic_gen()); // R2: the newest mic write wins (mic_muted_at_lock)
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let was_muted = mic_muted_at_lock(was_muted, mic_gen0);
            if let Some(call) = guard.as_mut() {
                if let Err(e) = call.restart_mic() {
                    eprintln!(
                        "[call] mic rebuild for the noise-suppression change failed: {e} — \
                         reverting noise suppression to {}",
                        prev.as_str()
                    );
                    tinhat_streamer::set_mic_ns_mode(prev);
                    let _ = call.restart_mic();
                    let _ = qt.queue(move |mut o| {
                        o.as_mut().set_mic_ns_mode(QString::from(prev.as_str()));
                        o.as_mut()
                            .set_mic_denoise(prev == tinhat_streamer::NsMode::Strong);
                        o.as_mut().set_status(QString::from(&format!(
                            "Noise suppression could not be changed — back to {}",
                            prev.as_str()
                        )));
                    });
                }
                call.set_mic_muted(was_muted);
            }
        });
    }

    /// Load the persisted AGC + NS toggles into `micAgc` / `micNs` for QML.
    pub fn refresh_mic_apm(mut self: Pin<&mut Self>) {
        let agc = tinhat_streamer::mic_agc();
        let ns = tinhat_streamer::mic_ns_mode();
        self.as_mut().set_mic_agc(agc);
        self.as_mut().set_mic_ns_mode(QString::from(ns.as_str()));
        self.as_mut().set_mic_denoise(ns == tinhat_streamer::NsMode::Strong);
    }

    /// #1 MUSIC: enumerate shareable audio sources OFF the Qt thread (a synchronous gst
    /// DeviceMonitor scan stalls the UI thread), then mirror the JSON list + the persisted
    /// source choice back into `audioSources` / `musicSourceName`.
    pub fn refresh_audio_sources(mut self: Pin<&mut Self>) {
        let saved = tinhat_streamer::music_source().unwrap_or_default();
        self.as_mut().set_music_source_name(QString::from(&saved));
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let json = enumerate(tinhat_streamer::list_audio_sources());
            let apps = crate::audioapps::list_audio_apps_json();
            let _ = qt.queue(move |mut o| {
                o.as_mut().set_audio_sources(QString::from(&json));
                o.as_mut().set_audio_apps(QString::from(&apps));
            });
        });
    }

    /// #1 MUSIC: start the music 2nd-track from a chosen PipeWire source `node` (empty =
    /// reuse the persisted source). Persists the choice; the streamer no-ops when not in a
    /// call, and we guard on `inCall` here for UI feedback.
    pub fn start_music_source(mut self: Pin<&mut Self>, node: &QString) {
        let node = node.to_string();
        // Persist + mirror FIRST — including outside a call: both the gear menu and the
        // Settings Audio pane advertise pick-ahead ("the selected source is remembered"),
        // so the choice must stick and the check mark must move even when the share
        // itself can't start yet.
        let chosen = if node.is_empty() {
            tinhat_streamer::music_source().unwrap_or_default()
        } else {
            tinhat_streamer::set_music_source(Some(node.clone()));
            node.clone()
        };
        if !chosen.is_empty() {
            self.as_mut().set_music_source_name(QString::from(&chosen));
        }
        if !*self.in_call() {
            self.as_mut().set_status(QString::from("Join a call to share audio"));
            return;
        }
        if chosen.is_empty() {
            self.as_mut().set_status(QString::from("Pick an audio source to share"));
            return;
        }
        if watch_refuses() {
            self.as_mut().set_status(QString::from(WATCH_HINT));
            return;
        }
        self.as_mut().set_music_playing(true);
        self.as_mut().set_status(QString::from("Sharing audio…"));
        let arg = if node.is_empty() { None } else { Some(node) };
        let qt = self.qt_thread();
        let since = tinhat_streamer::music_stops_now(); // 12.3.1: a Stop from this click on voids the start
        let starting = tinhat_streamer::music_starting(&since); // 12.3.1: shown as sharing until this start ends (or is void)
        crate::bridge::runtime().spawn(async move {
            let _starting = starting;
            if let Err(e) = tinhat_streamer::start_music_source_since(arg, tinhat_streamer::share_sound::Owner::Own, since).await {
                eprintln!("[call] start_music_source failed: {e}");
                let _ = qt.queue(move |mut o| {
                    o.as_mut().set_music_playing(false);
                    o.as_mut().set_status(QString::from(&format!("Audio share failed: {e}")));
                });
            }
        });
    }

    /// #4 AFK/BRB: cut/restore INCOMING remote audio (the streamer mutes all remote-audio
    /// gain elements reversibly without stomping #5 per-user mutes). Hiding/stopping the
    /// remote VIDEO tiles is done in QML (the tile delegates go invisible while away).
    pub fn set_away_privacy(self: Pin<&mut Self>, on: bool) {
        tinhat_streamer::set_away_privacy(on);
    }

    /// Deafen: mute/unmute ALL incoming call audio (output). Transient toggle (reset on each
    /// fresh call, see leave_call). Composes with AFK + #5 per-user mutes via the streamer's
    /// reversible reconcile, so un-deafening won't clobber a track the user muted individually.
    pub fn apply_deafen(mut self: Pin<&mut Self>, on: bool) {
        tinhat_streamer::set_deafened(on);
        self.as_mut().set_deafened(on);
    }

    /// Start a STANDALONE mic monitor (no call needed) feeding micLevelPre (raw) + micLevel
    /// (post-denoise) so the settings noise-cancel pane can show a live before/after meter.
    /// No-op if a monitor is already running.
    pub fn start_mic_monitor(self: Pin<&mut Self>) {
        // Build the gst monitor pipeline OFF the Qt GUI thread — matches every other gst
        // invokable in this file. A synchronous pipewiresrc build + PLAYING transition on
        // the Qt GUI thread (which is also driving the qml6glsink GL pipelines during a
        // call) is what crashed/stalled the app when the noise panel opened. Mirror the
        // started flag back on the Qt thread (false also drives the QML "unavailable" hint).
        mic_monitor_wanted().store(true, std::sync::atomic::Ordering::Relaxed);
        // 12.1.7 (Astra r1): watching — the meter opens no microphone (the streamer refuses too, and a watch beginning
        // stops a running one)
        if watch_ledger().watching() || tinhat_streamer::capture_barred() {
            eprintln!("[mic-monitor] not started — watching (Talk here first)");
            let mut me = self;
            me.as_mut().set_mic_monitoring(false);
            me.as_mut().set_status(QString::from(WATCH_HINT));
            return;
        }
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let ok = tinhat_streamer::start_mic_monitor();
            // If the panel was closed before the (async) build finished, the user no longer
            // wants the monitor — tear the just-built pipeline down so it can't leak / hold
            // the mic open forever (defeats the close-before-start-completes race).
            if ok && !mic_monitor_wanted().load(std::sync::atomic::Ordering::Relaxed) {
                tinhat_streamer::stop_mic_monitor();
                let _ = qt.queue(move |mut o| o.as_mut().set_mic_monitoring(false));
                return;
            }
            let _ = qt.queue(move |mut o| o.as_mut().set_mic_monitoring(ok));
        });
    }

    /// Stop the standalone mic monitor. Idempotent; never touches a live call's own mic.
    pub fn stop_mic_monitor(mut self: Pin<&mut Self>) {
        // Clear "wanted" (so an in-flight start tears itself down) + flip the flag
        // immediately (stops the QML level poll), then tear the pipeline down OFF the GUI
        // thread (NULLing a PipeWire pipeline can also block). stop_mic_monitor is idempotent
        // and only zeroes the shared mic level when it actually had a monitor running.
        mic_monitor_wanted().store(false, std::sync::atomic::Ordering::Relaxed);
        self.as_mut().set_mic_monitoring(false);
        crate::bridge::runtime().spawn(async move {
            // A newer start request (wanted flipped back to true while this task waited
            // for a runtime worker) supersedes this stop — don't tear down the monitor it
            // owns or is about to build. This is the Settings→noise-test handoff: close()
            // queues a stop and open() queues a start back-to-back.
            if !mic_monitor_wanted().load(std::sync::atomic::Ordering::Relaxed) {
                tinhat_streamer::stop_mic_monitor();
            }
        });
    }

    /// Start a STANDALONE speaker meter (no call needed) tapping the selected output sink's
    /// `.monitor` into outputLevel, so the settings Audio pane can show a live speaker meter.
    /// No-op if one is already running. Mirrors start_mic_monitor (off-GUI-thread build).
    pub fn start_output_monitor(self: Pin<&mut Self>) {
        // Build the gst monitor pipeline OFF the Qt GUI thread — a synchronous pipewiresrc
        // build + PLAYING transition on the GUI thread stalls it (same reason as the mic
        // monitor). Mirror the started flag back on the Qt thread.
        output_monitor_wanted().store(true, std::sync::atomic::Ordering::Relaxed);
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let ok = tinhat_streamer::start_output_monitor();
            // If the pane was closed before the (async) build finished, tear the just-built
            // pipeline down so it can't leak / hold the monitor open forever.
            if ok && !output_monitor_wanted().load(std::sync::atomic::Ordering::Relaxed) {
                tinhat_streamer::stop_output_monitor();
                let _ = qt.queue(move |mut o| o.as_mut().set_output_monitoring(false));
                return;
            }
            let _ = qt.queue(move |mut o| o.as_mut().set_output_monitoring(ok));
        });
    }

    /// Stop the standalone speaker meter. Idempotent; never touches a live call's playback.
    pub fn stop_output_monitor(mut self: Pin<&mut Self>) {
        // Clear "wanted" (so an in-flight start tears itself down) + flip the flag immediately
        // (stops the QML poll), then tear the pipeline down OFF the GUI thread.
        output_monitor_wanted().store(false, std::sync::atomic::Ordering::Relaxed);
        self.as_mut().set_output_monitoring(false);
        crate::bridge::runtime().spawn(async move {
            tinhat_streamer::stop_output_monitor();
        });
    }

    pub fn share_screen(self: Pin<&mut Self>) {
        self.share_screen_with_sound(&QString::default());
    }

    pub fn share_screen_with_sound(mut self: Pin<&mut Self>, audio: &QString) {
        let audio = audio.to_string();
        if !*self.in_call() || *self.sharing() {
            return;
        }
        if watch_refuses() {
            self.as_mut().set_status(QString::from(WATCH_HINT));
            return;
        }
        // 12.1.13 (reconnect-wedge): a share pressed during a reconnect only waited on it (the OS showed it live,
        // nothing went out). Say so instead, before the portal opens. Same words on web.
        if let Some(why) = tinhat_streamer::call_health::share_refusal(*self.reconnecting()) {
            self.as_mut().set_status(QString::from(why));
            return;
        }
        self.as_mut().set_status(QString::from("Preparing screen share…"));
        let since = tinhat_streamer::music_stops_now(); // 12.3.1: a stop from this press on voids this share's sound
        let pending = pending_share_begin(&audio, since); // 12.3.1: a pick until the video is out replaces this one
        let bound = since.session(); // 12.3.1: the call this share belongs to (release review 6b: the press's own snapshot)
        let qt = self.qt_thread();
        let qt_live = qt.clone();
        crate::bridge::runtime().spawn(async move {
            let result = async {
                let screencast = tinhat_streamer::pick_screencast()
                    .await
                    .map_err(|e| format!("portal: {e}"))?;
                let cell = current_call();
                let mut guard = cell.lock().await;
                // 12.3.1: bound to the call Share was pressed in: a picker answered after a Leave (and maybe a join of
                // another call) starts nothing here; its capture is closed and the person is told
                let call_now = guard.as_ref().map(|c| c.capture_session());
                if !tinhat_streamer::share_sound::share_still_bound(bound, call_now, tinhat_streamer::capture_lease::session()) {
                    drop(guard);
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), screencast.close()).await;
                    eprintln!("[call] share: the call changed while the picker was open — not started");
                    return Err(SHARE_CALL_CHANGED_STATUS.to_string());
                }
                let call = guard.as_mut().ok_or_else(|| "not in a call".to_string())?;
                if call.is_sharing() {
                    // 12.3.1: a second press that waited while another share started: it starts nothing, neither a
                    // video nor its sound (the live share keeps the sound picked with it)
                    drop(guard);
                    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), screencast.close()).await;
                    eprintln!("[call] share: another share went live meanwhile — this one not started");
                    return Ok(());
                }
                call.publish_screenshare(screencast)
                    .await
                    .map_err(|e| tinhat_streamer::call_health::share_error_text(&e))?;
                // 12.1.15: "sharing" is queued with the call still locked. A share that stops on its own is reported
                // by a task that needs this lock, so its "stopped" always reaches the UI after this, never before.
                // (12.3.1: queued before the sound starts, so a slow sound start never hides the live share's Stop)
                let status = sharing_status_line();
                let _ = qt_live.queue(move |mut o| {
                    o.as_mut().set_sharing(true);
                    o.as_mut().set_status(QString::from(&status));
                });
                // 12.3.1 (share_sound): the picked sound only now, the video being out, and the call let go first: a Leave
                // is never held up by a sound start (see start_owned_share_sound). The pick is taken while the call is
                // still held: no Stop and no later press falls between the video and the take.
                let (audio, since, starting) = pending_share_take_and_mark(&pending, since); // the last pick
                drop(guard);
                let sound = start_owned_share_sound(&audio, since, starting).await;
                let _ = qt_live.queue(move |mut o| o.as_mut().after_share_sound_start(sound));
                Ok::<(), String>(())
            }
            .await;
            share_start_failed_sound(&result, since, &pending).await; // 12.3.1: the start-failure branch
            settle_after_not_connected(&result).await;
            let _ = qt.queue(move |mut o| match result {
                Ok(()) => {} // (shown already, with the call locked)
                Err(e) => {
                    eprintln!("[call] share failed: {e}");
                    // 12.1.13 (Astra r3): a late not-connected line never covers a join that runs since
                    if e != tinhat_streamer::call_health::NOT_CONNECTED_ERR || share_line_may_replace(&o.status().to_string()) {
                        o.as_mut().set_status(QString::from(&share_failed_status(&e)));
                    }
                }
            });
        });
    }

    /// Windows: enumerate capturable monitors + top-level windows for the QML picker.
    /// Cheap synchronous Win32 walk — safe on the GUI thread. Linux: always `[]`.
    pub fn share_sources(self: Pin<&mut Self>) -> QString {
        #[cfg(windows)]
        {
            let list: Vec<serde_json::Value> = tinhat_streamer::list_share_sources()
                .into_iter()
                .map(|s| {
                    serde_json::json!({
                        // handle as STRING: HWNDs are 64-bit and JS numbers lose
                        // integer precision past 2^53.
                        "kind": s.kind, "handle": s.handle.to_string(), "label": s.label,
                    })
                })
                .collect();
            return QString::from(&serde_json::Value::Array(list).to_string());
        }
        #[allow(unreachable_code)]
        QString::from("[]")
    }

    /// Start sharing the picker-chosen source. Same publish flow as share_screen,
    /// with the portal pick replaced by ScreenCast::from_parts (which re-validates
    /// the handle — the window may have closed since the list was built).
    pub fn share_screen_source(self: Pin<&mut Self>, kind: &QString, handle: &QString) {
        self.share_screen_source_with_sound(kind, handle, &QString::default());
    }

    pub fn share_screen_source_with_sound(mut self: Pin<&mut Self>, kind: &QString, handle: &QString, audio: &QString) {
        #[cfg(not(windows))]
        {
            let _ = (kind, handle, audio);
        }
        #[cfg(windows)]
        {
            if !*self.in_call() || *self.sharing() {
                return;
            }
            if watch_refuses() {
                self.as_mut().set_status(QString::from(WATCH_HINT));
                return;
            }
            if let Some(why) = tinhat_streamer::call_health::share_refusal(*self.reconnecting()) {
                self.as_mut().set_status(QString::from(why)); // 12.1.13, as share_screen
                return;
            }
            let kind = kind.to_string();
            let handle: u64 = handle.to_string().parse().unwrap_or(0);
            let audio = audio.to_string();
            self.as_mut().set_status(QString::from("Preparing screen share…"));
            let since = tinhat_streamer::music_stops_now(); // 12.3.1: a stop from this press on voids this share's sound
            let pending = pending_share_begin(&audio, since); // 12.3.1: a pick until the video is out replaces this one
            let bound = since.session(); // 12.3.1: the call this share belongs to (release review 6b: the press's own snapshot)
            let qt = self.qt_thread();
            let qt_live = qt.clone();
            crate::bridge::runtime().spawn(async move {
                let result = async {
                    let screencast = tinhat_streamer::ScreenCast::from_parts(&kind, handle)
                        .map_err(|e| format!("capture: {e}"))?;
                    let cell = current_call();
                    let mut guard = cell.lock().await;
                    // 12.3.1: bound to the call Share was pressed in: a picker answered after a Leave (and maybe a join of
                    // another call) starts nothing here; its capture is closed and the person is told
                    let call_now = guard.as_ref().map(|c| c.capture_session());
                    if !tinhat_streamer::share_sound::share_still_bound(bound, call_now, tinhat_streamer::capture_lease::session()) {
                        drop(guard);
                        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), screencast.close()).await;
                        eprintln!("[call] share: the call changed while the picker was open — not started");
                        return Err(SHARE_CALL_CHANGED_STATUS.to_string());
                    }
                    let call = guard.as_mut().ok_or_else(|| "not in a call".to_string())?;
                    if call.is_sharing() {
                        // 12.3.1: a second press that waited while another share started: it starts nothing, neither a
                        // video nor its sound (the live share keeps the sound picked with it)
                        drop(guard);
                        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), screencast.close()).await;
                        eprintln!("[call] share: another share went live meanwhile — this one not started");
                        return Ok(());
                    }
                    call.publish_screenshare(screencast)
                        .await
                        .map_err(|e| tinhat_streamer::call_health::share_error_text(&e))?;
                    // 12.1.15: "sharing" is queued with the call still locked. A share that stops on its own is reported
                    // by a task that needs this lock, so its "stopped" always reaches the UI after this, never before.
                    // (12.3.1: queued before the sound starts, so a slow sound start never hides the live share's Stop)
                    let _ = qt_live.queue(move |mut o| {
                        o.as_mut().set_sharing(true);
                        o.as_mut().set_status(QString::from("Sharing screen"));
                    });
                    // 12.3.1 (share_sound): the picked sound only now, the video being out, and the call let go first: a
                    // Leave is never held up by a sound start (see start_owned_share_sound). The pick is taken while the
                    // call is still held: no Stop and no later press falls between the video and the take.
                    let (audio, since, starting) = pending_share_take_and_mark(&pending, since); // the last pick
                    drop(guard);
                    let sound = start_owned_share_sound(&audio, since, starting).await;
                    let _ = qt_live.queue(move |mut o| o.as_mut().after_share_sound_start(sound));
                    Ok::<(), String>(())
                }
                .await;
                share_start_failed_sound(&result, since, &pending).await; // 12.3.1: the start-failure branch
                settle_after_not_connected(&result).await;
                let _ = qt.queue(move |mut o| match result {
                    Ok(()) => {} // (shown already, with the call locked)
                    Err(e) => {
                        eprintln!("[call] share failed: {e}");
                        if e != tinhat_streamer::call_health::NOT_CONNECTED_ERR || share_line_may_replace(&o.status().to_string()) {
                            o.as_mut().set_status(QString::from(&share_failed_status(&e)));
                        }
                    }
                });
            });
        }
    }

    pub fn set_tile_tuned_in(self: Pin<&mut Self>, id: &QString, tuned: bool) {
        tinhat_streamer::set_tile_tuned_in(&id.to_string(), tuned);
    }

    pub fn pick_camera(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        let raw = desired_video_tiles().lock().unwrap().raw.clone().unwrap_or_default();
        let Some(t) = raw.iter().find(|t| t.get("id").and_then(serde_json::Value::as_str) == Some(id.as_str())) else { return };
        let p = t.get("participant").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
        // my self-view is one of MY cameras (review r2); everyone else's: the person the server vouches for
        let person = if p == "You" {
            let me = my_call_identity();
            me.rfind(':').filter(|&i| i > 0).map(|i| me[..i].to_string()).unwrap_or_default()
        } else {
            crate::persontiles::person_of(&p, &tinhat_streamer::participant_attributes(&p))
        };
        if person.is_empty() {
            return;
        }
        let mut m = cam_pick().lock().unwrap();
        m.1.insert(person, id);
        m.0 += 1; // the poll refolds (fold_rev)
    }

    pub fn apply_share_recording_only(mut self: Pin<&mut Self>, on: bool) {
        tinhat_streamer::set_share_recording_only(on);
        self.as_mut().set_share_rec_only(on);
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let guard = cell.lock().await;
            if let Some(call) = guard.as_ref() {
                call.announce_recording_only().await;
            }
        });
    }

    pub fn refresh_rec_only_flags(mut self: Pin<&mut Self>) {
        let j = QString::from(&tinhat_streamer::rec_only_flags_json());
        if *self.rec_only_flags() != j {
            self.as_mut().set_rec_only_flags(j);
        }
    }

    pub fn apply_game_chat(mut self: Pin<&mut Self>, on: bool) {
        // 9.4: game chat and a corner never overlap — switching game chat on leaves the corner.
        if on && !tinhat_streamer::corner_mine().is_empty() {
            tinhat_streamer::corner_leave();
        }
        tinhat_streamer::set_local_game_chat(on);
        self.as_mut().set_game_chat(on);
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let guard = cell.lock().await;
            if let Some(call) = guard.as_ref() {
                call.announce_game_chat().await;
            }
        });
    }

    pub fn refresh_game_chat(mut self: Pin<&mut Self>) {
        let j = QString::from(&tinhat_streamer::game_chat_json());
        if *self.game_chat_peers() != j {
            self.as_mut().set_game_chat_peers(j);
        }
        let on = tinhat_streamer::local_game_chat();
        if *self.game_chat() != on {
            self.as_mut().set_game_chat(on);
        }
    }

    pub fn pull_aside(mut self: Pin<&mut Self>, target: &QString) -> QString {
        match tinhat_streamer::corner_pull(&target.to_string()) {
            Ok(_) => {
                self.as_mut().refresh_corners();
                QString::default()
            }
            Err(e) => QString::from(e.as_str()),
        }
    }

    pub fn join_corner(mut self: Pin<&mut Self>, target: &QString) -> QString {
        match tinhat_streamer::corner_join(&target.to_string()) {
            Ok(_) => {
                self.as_mut().refresh_corners();
                QString::default()
            }
            Err(e) => QString::from(e.as_str()),
        }
    }

    pub fn leave_corner(mut self: Pin<&mut Self>) {
        tinhat_streamer::corner_leave();
        self.as_mut().refresh_corners();
    }

    pub fn refresh_corners(mut self: Pin<&mut Self>) {
        tinhat_streamer::corner_tick();
        let pend = tinhat_streamer::take_corner_announcements();
        let gc = tinhat_streamer::take_game_chat_announce_due();
        if !pend.is_empty() || gc {
            crate::bridge::runtime().spawn(async move {
                let cell = current_call();
                let guard = cell.lock().await;
                if let Some(call) = guard.as_ref() {
                    for (id, pull) in pend {
                        call.announce_corner(&id, &pull).await;
                    }
                    if gc {
                        call.announce_game_chat().await;
                    }
                }
            });
        }
        let j = QString::from(&tinhat_streamer::corner_json());
        if *self.corner_json() != j {
            self.as_mut().set_corner_json(j);
        }
    }

    pub fn set_tile_watched(self: Pin<&mut Self>, id: &QString, watched: bool) {
        tinhat_streamer::set_tile_watched(&id.to_string(), watched);
    }

    pub fn stop_screen(mut self: Pin<&mut Self>) {
        self.as_mut().set_sharing(false);
        self.as_mut().set_status(QString::from("In call"));
        // 12.3.1 (share_sound): the share's own sound ends with it (stop_screenshare tears it down first); the
        // person's own sound keeps going and is announced, now
        self.as_mut().after_share_end();
        crate::bridge::runtime().spawn(async move {
            // 12.3.1: the share's own sound is silenced now, before waiting for the call (a start holding it can take
            // a while); stop_screenshare below tears down anything that start still stores
            tinhat_streamer::teardown_owned_aux();
            let cell = current_call();
            let mut guard = cell.lock().await;
            if let Some(call) = guard.as_mut() {
                call.stop_screenshare().await;
            }
        });
    }

    /// Where the mic should be, given the three inputs that decide it. Pure so the gate
    /// can check every combination without a call, a device, or a keyboard.
    ///
    /// The rule that matters: with push-to-talk ON the mic is muted unless the key is
    /// held, and toggling mute by hand does NOT override that — otherwise you press the
    /// mute button once, forget, and broadcast your room for the rest of the evening.
    /// BRB (2026-11-13): while I am away a held key never un-mutes (crate::ptt_rules::target_muted, shared vectors).
    pub(crate) fn ptt_target_muted(ptt_on: bool, holding: bool, manual_muted: bool) -> bool {
        crate::ptt_rules::target_muted(ptt_on, holding, manual_muted, crate::afk_ctl::afk_intent())
    }

    /// Turn push-to-talk on or off (persisted). Switching it ON mutes immediately, so
    /// enabling it mid-call cannot leave you live while you look for the key.
    /// Load the persisted preference into the property. Called once at startup; without
    /// it the toggle reads OFF every launch while the file says otherwise.
    pub fn restore_push_to_talk(mut self: Pin<&mut Self>) {
        let on = ptt_pref();
        self.as_mut().set_push_to_talk(on);
        // 11.3 same room: the remembered-pairs store + the auto-link pref (once, at startup).
        tinhat_streamer::same_room_set_store_path(crate::platform::app_data_dir().join("sameroom_pairs.json"));
        let auto = same_room_auto_pref();
        tinhat_streamer::same_room_set_auto(auto);
        self.as_mut().set_same_room_auto(auto);
        if self.same_room_json().is_empty() {
            self.as_mut().set_same_room_json(QString::from("{}"));
        }
        // RBAC: callPermsJson is "{}" outside a call (a derived Default leaves it "").
        if self.call_perms_json().is_empty() {
            self.as_mut().set_call_perms_json(QString::from("{}"));
        }
    }

    pub fn enable_push_to_talk(mut self: Pin<&mut Self>, on: bool) {
        self.as_mut().set_push_to_talk(on);
        set_ptt_pref(on);
        // 4-9 (2026-11-14): either way a hold ends and the mic is muted (mic_mode.rs). Turning it OFF mid-hold used to keep
        // the hold's open mic (the target came from the live mic_muted), and the release then returned early: a hot mic.
        PTT_TAIL_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst); // a pending release tail does nothing now
        let (speaking, target) = crate::mic_mode::ptt_toggled(on);
        self.as_mut().set_ptt_speaking(speaking);
        self.force_mic_muted(target);
    }

    /// The hold key changed state. Idempotent: a key repeat that slips through, or a
    /// release we already handled, must not toggle anything.
    pub fn ptt_press_starts(&self, key: &QString, text_focus: bool) -> bool {
        crate::ptt_rules::press_starts_hold(&key.to_string(), text_focus)
    }
    pub fn ptt_press_starts_exact(&self, key: &QString, other_mods: bool, text_focus: bool, popup: bool) -> bool {
        crate::ptt_rules::press_starts_in(&key.to_string(), popup, other_mods, text_focus)
    }
    pub fn ptt_chord_ends(&self, held: &QString) -> bool {
        crate::ptt_rules::chord_ends_hold(&held.to_string(), false, false)
    }
    pub fn mic_meter_hint(&self) -> QString {
        let why = if watch_ledger().watching() || tinhat_streamer::capture_barred() { "watching" } else { tinhat_streamer::mic_monitor_why() };
        QString::from(crate::meter_hint::meter_hint(why))
    }
    pub fn ptt_hint(&self, key: &QString) -> QString {
        QString::from(crate::ptt_rules::muted_hint(&key.to_string()).as_str())
    }
    pub fn lab_force_drop(&self) -> bool {
        #[cfg(tinhat_env_selftests)]
        {
            if std::env::var_os("TINHAT_LABDRIVE_DROP").is_none() {
                return false;
            }
            crate::bridge::runtime().spawn(async {
                let cell = current_call();
                let guard = cell.lock().await;
                match guard.as_ref() {
                    Some(c) if c.lab_force_terminal_drop() => {}
                    _ => eprintln!("[call] lab: no call to drop (or it already ended)"),
                }
            });
            true
        }
        #[cfg(not(tinhat_env_selftests))]
        {
            false
        }
    }
    pub fn lab_mic_late_hold(&self, ms: i32) -> bool {
        #[cfg(tinhat_env_selftests)]
        {
            if std::env::var_os("TINHAT_LABDRIVE_MICHOLD").is_none() || ms <= 0 {
                return false;
            }
            LAB_MIC_LATE_HOLD_MS.store(ms.min(10_000) as u64, std::sync::atomic::Ordering::SeqCst);
            true
        }
        #[cfg(not(tinhat_env_selftests))]
        {
            let _ = ms;
            false
        }
    }
    pub fn carry_tile(&self, participant: &QString, kind: &QString, until: f64, tiles: &QString, now: f64) -> QString {
        let arr: Vec<serde_json::Value> = serde_json::from_str(&tiles.to_string()).unwrap_or_default();
        let ms = |x: f64| if x.is_finite() && x > 0.0 { x as u64 } else { 0 };
        QString::from(crate::tilecarry::carry_target(&participant.to_string(), &kind.to_string(), ms(until), &arr, ms(now)).unwrap_or_default().as_str())
    }
    pub fn ptt_hold(mut self: Pin<&mut Self>, down: bool) {
        // BRB privacy (2026-11-13): a press while I am away opens nothing (ptt_rules::hold_speaks)
        let away = crate::afk_ctl::afk_intent();
        let speaking = crate::ptt_rules::hold_speaks(down, away);
        if down && !speaking {
            eprintln!("[ptt] press ignored: away (BRB)");
        }
        if !*self.push_to_talk() {
            return;
        }
        // P15: every press/release cancels a release tail still pending (a press in the tail continues the hold)
        let gen = PTT_TAIL_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if *self.ptt_speaking() == speaking {
            return;
        }
        let tail = crate::ptt_rules::release_tail_ms(away);
        if speaking || tail == 0 {
            self.as_mut().set_ptt_speaking(speaking);
            let target = Self::ptt_target_muted(true, speaking, true);
            self.force_mic_muted(target);
            return;
        }
        // P15: the mic stays open `tail` ms more so the last word isn't cut; pttSpeaking stays true until then
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(tail)).await;
            let _ = qt.queue(move |mut o| {
                if PTT_TAIL_GEN.load(std::sync::atomic::Ordering::SeqCst) != gen || !*o.ptt_speaking() {
                    return;
                }
                o.as_mut().set_ptt_speaking(false);
                let target = qobject::CallController::ptt_target_muted(true, false, true);
                o.force_mic_muted(target);
            });
        });
    }

    pub fn join_call_pressed(mut self: Pin<&mut Self>, room_id: &QString) {
        // a press is a normal join — a new episode (while a call is up or connecting it joins nothing and the episode
        // stays as it is; during a teardown it is queued behind it)
        let phase = self.watch_phase();
        let d = watch_ledger().press_join(&room_id.to_string(), phase);
        self.as_mut().run_watch_decision(d, "join press");
    }

    pub fn watch_call(mut self: Pin<&mut Self>, room_id: &QString) {
        // 12.1.6: Watch is OFF (assembly-042 release review: rejoin paths could still capture the microphone of a
        // watching device). The op is refused; it returns in 12.1.7.
        if !WATCH_AVAILABLE {
            eprintln!("[call] watch refused: not available in this version");
            self.as_mut().set_status(QString::from(WATCH_OFF_NOTE));
            return;
        }
        // Watch needs the server's subscribe-only token (WATCH-LEASE/DESIGN.md §1.5): an older server offers no Watch
        if !crate::server_offer::pad_watch_offered() {
            eprintln!("[call] watch refused: this server doesn't mint Watch tokens");
            self.as_mut().set_status(QString::from(crate::livekit::WATCH_NOT_HERE_TEXT));
            return;
        }
        let phase = self.watch_phase();
        let d = watch_ledger().press_watch(&room_id.to_string(), phase);
        if watch_ledger().watching() {
            // Layer 2 (Astra r3 #5): the press closes the streamer's capture bar NOW (a queued watch too: an old call's
            // re-publish waiting on its mutex finds it closed) and revokes every capture lease — what they hold stops,
            // work in flight stands down at its next step; the watch join waits for them (begin_join)
            tinhat_streamer::set_capture_barred(true);
            let n = tinhat_streamer::capture_lease::revoke("watch");
            if n > 0 {
                eprintln!("[lease] the Watch press stopped {n} capture operation(s) in flight");
            }
            self.as_mut().set_status(QString::from(WATCH_MIC_NOTE)); // Step A: the plain note
            // round 10: the speaker-output taps (meter, hear sniffer) close their devices now, off the Qt thread (their
            // gates closed in the revoke); playback is untouched — the watcher keeps hearing the call
            crate::bridge::runtime().spawn_blocking(tinhat_streamer::retire_output_taps_if_barred);
            crate::bridge::runtime().spawn_blocking(tinhat_streamer::voicenote::retire_if_barred); // voice notes: into review
            set_keys_receive_only(true); // no media key leaves this device from the press on (a queued watch too)
        }
        self.as_mut().run_watch_decision(d, "watch");
    }

    pub fn pad_watch_offered(self: Pin<&mut Self>) -> bool {
        WATCH_AVAILABLE && crate::server_offer::pad_watch_offered()
    }

    pub fn watch_talk(mut self: Pin<&mut Self>, on: bool) {
        if !*self.watching() {
            return;
        }
        if !on {
            self.as_mut().force_mic_muted(true);
            return;
        }
        // review #2: a moderator's mute holds here as on the mic button (nothing changes, the lock notice says why)
        if *self.server_muted() {
            let by = self.server_muted_by().to_string();
            let by = if by.is_empty() { "A moderator".to_string() } else { by };
            self.as_mut().set_status(QString::from(&format!("{by} muted your mic for everyone — ask them to unmute you")));
            return;
        }
        // Talk here (WATCH-LEASE/DESIGN.md §1.6): the watch connection's token is subscribe-only, so it can never be
        // given the mic. Talking = Stop watching + a Join PRESS of the same call, queued behind the teardown: a new
        // normal episode with a normal token and identity. The bar stays closed until that normal join starts.
        let room = self.room_id().to_string();
        if room.is_empty() {
            return;
        }
        eprintln!("[watch] Talk here: leaving the watch connection of {room}, then a normal join");
        self.as_mut().leave_call();
        self.as_mut().join_call_pressed(&QString::from(&room));
    }

    pub fn watch_hear(mut self: Pin<&mut Self>, on: bool) {
        if !*self.watching() {
            return;
        }
        if !on && !*self.no_capture() {
            self.as_mut().force_mic_muted(true);
        }
        self.as_mut().apply_deafen(!on);
    }

    pub fn toggle_mic(mut self: Pin<&mut Self>) {
        // Pad QOL (review #1): watching with no mic chosen — the mic button (and every shortcut calling it) never opens
        // the mic; only "Talk here" does
        if *self.no_capture() && (*self.in_call() || *self.connecting()) {
            self.as_mut().set_status(QString::from("You're watching — use Talk here to talk from this device"));
            return;
        }
        // RBAC: a server mute locks the button — say why instead of flipping a mic the
        // SFU won't take anyway.
        if *self.server_muted() {
            let by = self.server_muted_by().to_string();
            let by = if by.is_empty() { "A moderator".to_string() } else { by };
            self.as_mut().set_status(QString::from(&format!(
                "{by} muted your mic for everyone — ask them to unmute you"
            )));
            return;
        }
        let muted = !*self.mic_muted();
        if muted {
            handoff().lock().unwrap().user_mute(); // PAD-PHONE Step B: the user's mute is kept
            self.apply_mic(true);
        } else {
            self.request_unmute(); // PAD-PHONE Step B: through the handoff (deferred while the phone has the mic)
        }
    }

    /// PAD-PHONE Step B (clients round 2 #1): EVERY unmute request (the mic button, push-to-talk, the Pad's unmute, BRB's
    /// return, "Take the mic back") — the one deferred handoff while the phone holds the mic or a restore is pending.
    fn request_unmute(mut self: Pin<&mut Self>) {
        let mic = self.mic_view();
        let phone = phone_view();
        let acts = {
            let mut h = handoff().lock().unwrap();
            let has = hold_has_session(&h);
            h.user_unmute(mic, &phone, has)
        };
        self.as_mut().run_handoff(acts);
    }

    /// The local mic's flags the handoff reads.
    fn mic_view(&self) -> crate::mic_handoff::Mic {
        crate::mic_handoff::Mic {
            muted: *self.mic_muted(),
            server_muted: *self.server_muted(),
            ptt: *self.push_to_talk() && !*self.ptt_speaking(),
            afk: crate::afk_ctl::afk_intent(),
            watching: *self.no_capture(),
        }
    }

    /// Carry out the handoff's actions (its own mutes never count as the user's).
    fn run_handoff(mut self: Pin<&mut Self>, acts: Vec<crate::mic_handoff::Act>) {
        use crate::mic_handoff::Act;
        for a in acts {
            match a {
                Act::Mute => self.as_mut().apply_mic(true),
                Act::Unmute => self.as_mut().apply_mic(false),
                Act::CancelSession => {
                    if let Some(n) = crate::pad_ctl::node() {
                        n.cancel_take();
                    }
                }
                Act::Status(s) => self.as_mut().set_status(QString::from(s)),
            }
        }
    }

    pub fn pad_take(mut self: Pin<&mut Self>, on: bool, sid: &QString) {
        if !*self.in_call() {
            return;
        }
        let mic = self.mic_view();
        let sid = sid.to_string();
        let acts = {
            let mut h = handoff().lock().unwrap();
            if on { h.pad_take(&sid, mic) } else { h.pad_release(&sid, mic, &phone_view()) }
        };
        self.as_mut().run_handoff(acts);
    }

    pub fn pad_take_released(mut self: Pin<&mut Self>, sid: &QString) {
        let mic = self.mic_view();
        let acts = handoff().lock().unwrap().pad_release(&sid.to_string(), mic, &phone_view());
        self.as_mut().run_handoff(acts);
    }

    pub fn take_mic_back(self: Pin<&mut Self>) {
        self.request_unmute();
    }

    pub fn handoff_tick(mut self: Pin<&mut Self>) -> bool {
        if !*self.in_call() {
            handoff().lock().unwrap().left();
            return false;
        }
        let mic = self.mic_view();
        let acts = handoff().lock().unwrap().tick(crate::persontiles_now_ms(), mic, &phone_view());
        self.as_mut().run_handoff(acts);
        handoff().lock().unwrap().held()
    }

    /// Set the mic and apply it to the live call (the old force_mic_muted body; a moderator's mute keeps the SFU side).
    fn apply_mic(mut self: Pin<&mut Self>, muted: bool) {
        self.as_mut().set_mic_muted(muted);
        // 5-1 (fix1216): the encoder goes silent / live NOW; the publication mute below waits for the call's lock (a share
        // restart may hold it for seconds). Before the server-mute return (review r2): under a moderator's mute the SFU
        // side holds it, and the server unmute's re-publish must find the gate open.
        tinhat_streamer::set_mic_tx_muted(muted);
        // 4-9 (review): the newest write wins. Each write is its own task, and two tasks can take the call lock out of
        // order: a hold's unmute landing after the mode change's mute reopened the mic while the UI said muted.
        // R2: every mic choice is a new generation, a server-blocked unmute too: a rebuild or the moderator's-unmute
        // restore captured before it then publishes this choice, not its own older one (it used to see no newer write
        // and re-muted the publication under a live UI). The moderator's mute itself stays: no write reaches the SFU
        // while it holds, and mic_muted_at_lock publishes muted until it is lifted.
        let gen = mic_gen() + 1;
        MIC_APPLY.store(crate::mic_mode::pack_mic(gen, muted), std::sync::atomic::Ordering::SeqCst);
        if !muted && *self.server_muted() {
            return; // no write: the SFU side holds the mute (a pending mute write is superseded: it is the older choice)
        }
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let guard = cell.lock().await;
            if !crate::mic_mode::write_is_current(gen, mic_gen()) {
                return; // a newer write has run, or will (it carries the person's latest choice)
            }
            if let Some(call) = guard.as_ref() {
                // R2 (review round): a moderator's mute that landed after this write was queued holds (never hot)
                call.set_mic_muted(muted || tinhat_streamer::call::i_am_server_muted());
            }
        });
    }

    /// Explicitly set the mic muted state (NOT a toggle) and apply it to the live call. Unlike
    /// `toggle_mic` this is idempotent and direction-safe: `force_mic_muted(false)` ALWAYS
    /// unmutes + drives the gst pipeline to Playing (resuming capture), even if `mic_muted`
    /// already read false-but-Paused. The AFK/BRB restore uses it so coming back can't be
    /// defeated by a stale toggle/mirror state.
    pub fn force_mic_muted(mut self: Pin<&mut Self>, muted: bool) {
        // RBAC: while server-muted the INTENT is recorded (it decides what happens when the
        // moderator unmutes us) but no unmute reaches the SFU (apply_mic).
        // PAD-PHONE Step B: a mute is the user's (kept by the handoff); an unmute goes through the handoff.
        if muted {
            handoff().lock().unwrap().user_mute();
            self.as_mut().apply_mic(true);
        } else {
            self.as_mut().request_unmute();
        }
    }

    /// Toggle the local camera: publish (with a qml6glsink self-view tile bound on the
    /// GUI thread via the existing attach loop) / unpublish. The self-view rides the
    /// SAME videoGrid Repeater as remote tiles (id "vid_selfview").
    pub fn toggle_camera(mut self: Pin<&mut Self>) {
        if !*self.in_call() {
            return;
        }
        let turning_on = !*self.camera_on();
        if turning_on && watch_refuses() {
            self.as_mut().set_status(QString::from(WATCH_HINT));
            return;
        }
        self.as_mut().set_camera_on(turning_on);
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let Some(call) = guard.as_mut() else { return };
            if turning_on {
                match call.publish_camera(None, true).await {
                    Ok(ptr) => {
                        if ptr != 0 {
                            video_registry().lock().unwrap().insert(SELFVIEW_ID.to_string(), ptr);
                        }
                        selfview_active().store(true, std::sync::atomic::Ordering::Relaxed);
                        let _ = qt.queue(|mut o| {
                            o.as_mut().set_status(QString::from("Camera on"));
                            let cur = o.as_ref().video_tiles().to_string();
                            o.as_mut().set_video_tiles(QString::from(&inject_selfview(&cur)));
                        });
                    }
                    Err(e) => {
                        // Camera failed to start, but we're still in the call — keep the
                        // self-view tile (it just stays on the avatar placeholder).
                        let _ = qt.queue(move |mut o| {
                            o.as_mut().set_camera_on(false);
                            o.as_mut().set_status(QString::from(&format!("Camera failed: {e}")));
                        });
                    }
                }
            } else {
                // Turning the camera OFF: tear the self-view pipeline down but KEEP the
                // tile in the grid (selfview stays active for the whole call). The C++
                // detach removes the GL surface so the avatar placeholder shows again,
                // and the QML self-tile resets so toggling the camera back on re-attaches.
                call.unpublish_camera().await;
                let _ = qt.queue(|mut o| {
                    video_registry().lock().unwrap().remove(SELFVIEW_ID);
                    crate::video::detach(SELFVIEW_ID); // remove GL surface -> reveal avatar
                    o.as_mut().set_status(QString::from("Camera off"));
                });
            }
        });
    }

    pub fn refresh_outputs(self: Pin<&mut Self>) {
        // Enumerate AND read the persisted SPEAKER choice OFF the Qt thread, then mirror both
        // the menu checkmark name and the device list back. The first read of the saved-device
        // cell can run a synchronous gst DeviceMonitor scan (validation), which on the UI thread
        // stalls/crashes it — so it must not run inline here.
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let saved = tinhat_streamer::call::playback_target_node().unwrap_or_default();
            let json = enumerate(tinhat_streamer::call::list_audio_outputs());
            let _ = qt.queue(move |mut o| {
                o.as_mut().set_output_name(QString::from(&saved));
                o.as_mut().set_outputs(QString::from(&json));
            });
        });
    }

    pub fn set_output(mut self: Pin<&mut Self>, node: &QString) {
        let node = node.to_string();
        tinhat_streamer::call::set_playback_target(
            if node.is_empty() { None } else { Some(node.clone()) },
        );
        self.as_mut().set_output_name(QString::from(&node));
        // Under AEC, set_playback_target deliberately does NOT touch the live sinks (they
        // must stay on the EC reference sink) — the module's sink_master is what follows
        // the new speaker. apply_aec reloads it against the new device and re-points the
        // sinks exactly once; it ends in restart_mic, so preserve mute like set_input does.
        let (was_muted, mic_gen0) = (*self.mic_muted(), mic_gen()); // R2: the newest mic write wins (mic_muted_at_lock)
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let was_muted = mic_muted_at_lock(was_muted, mic_gen0);
            if let Some(call) = guard.as_mut() {
                if tinhat_streamer::aec_enabled() {
                    if let Err(e) = call.apply_aec() {
                        eprintln!("[aec] output rebind failed: {e}");
                    }
                    call.set_mic_muted(was_muted);
                }
            }
        });
        // If the speaker meter is running (settings Audio pane open), re-point it at the NEW
        // sink's `.monitor` — OFF the Qt GUI thread (a pipewiresrc build + PLAYING transition
        // would stall it). stop-then-start in ONE task so they can't race (a separate stop/start
        // spawn pair could let start no-op against the not-yet-torn-down old pipeline).
        if output_monitor_wanted().load(std::sync::atomic::Ordering::Relaxed) {
            let qt = self.qt_thread();
            crate::bridge::runtime().spawn(async move {
                tinhat_streamer::stop_output_monitor();
                let ok = tinhat_streamer::start_output_monitor();
                let _ = qt.queue(move |mut o| o.as_mut().set_output_monitoring(ok));
            });
        }
    }

    pub fn refresh_inputs(self: Pin<&mut Self>) {
        // Read the persisted MIC choice + enumerate OFF the Qt thread (the first saved-device
        // cell read can trigger a synchronous gst DeviceMonitor scan that stalls the UI), then
        // mirror the checkmark name + device list back.
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let saved = tinhat_streamer::call::mic_target_node().unwrap_or_default();
            let json = enumerate(tinhat_streamer::call::list_audio_inputs());
            let _ = qt.queue(move |mut o| {
                o.as_mut().set_input_name(QString::from(&saved));
                o.as_mut().set_inputs(QString::from(&json));
            });
        });
    }

    pub fn set_input(mut self: Pin<&mut Self>, node: &QString) {
        let node = node.to_string();
        tinhat_streamer::call::set_mic_target(
            if node.is_empty() { None } else { Some(node.clone()) },
        );
        self.as_mut().set_input_name(QString::from(&node));
        // Re-point the live mic at the new source, PRESERVING mute (restart_mic rebuilds the
        // capture pipeline to Playing — without this a muted mic would resume capturing locally
        // and the self-waveform would animate while the UI still says muted).
        //
        // Under AEC the capture reads the EC source, NOT the chosen device — what must be
        // re-bound to the new mic is the module's source_master, so route through apply_aec
        // (a bare restart_mic would rebuild against the ec_source still wired to the OLD
        // mic, making the device picker a silent no-op while AEC is on).
        let (was_muted, mic_gen0) = (*self.mic_muted(), mic_gen()); // R2: the newest mic write wins (mic_muted_at_lock)
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            let was_muted = mic_muted_at_lock(was_muted, mic_gen0);
            if let Some(call) = guard.as_mut() {
                let r = if tinhat_streamer::aec_enabled() {
                    call.apply_aec()
                } else {
                    call.restart_mic()
                };
                if let Err(e) = r {
                    eprintln!("[call] mic re-point failed: {e}");
                    // Surface it (live friends feedback: switches failed silently and
                    // read as "the call broke"). restart_mic keeps the OLD device
                    // running on failure, so say exactly that.
                    // 10.5 (audio review #8): with echo cancellation the old capture is retired FIRST,
                    // so "still using the previous microphone" was not always true.
                    let down = tinhat_streamer::mic_capture_down();
                    let _ = qt.queue(move |mut o| {
                        o.as_mut().set_status(QString::from(if down {
                            "Mic switch failed — the mic is off for now; the app keeps retrying (or pick another input)"
                        } else {
                            "Mic switch failed — still using the previous microphone"
                        }));
                    });
                }
                call.set_mic_muted(was_muted);
            }
        });
    }

    pub fn refresh_cameras(self: Pin<&mut Self>) {
        // Read the persisted CAMERA choice + enumerate OFF the Qt thread (the first saved-device
        // cell read can trigger a synchronous gst DeviceMonitor scan that stalls the UI), then
        // mirror the checkmark name + device list back.
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let saved = tinhat_streamer::call::camera_target_node().unwrap_or_default();
            let json = enumerate(tinhat_streamer::call::list_cameras());
            let _ = qt.queue(move |mut o| {
                o.as_mut().set_camera_name(QString::from(&saved));
                o.as_mut().set_cameras(QString::from(&json));
            });
        });
    }

    pub fn set_camera(mut self: Pin<&mut Self>, node: &QString) {
        let node = node.to_string();
        tinhat_streamer::call::set_camera_target(
            if node.is_empty() { None } else { Some(node.clone()) },
        );
        self.as_mut().set_camera_name(QString::from(&node));
        // Re-point the live camera at the new device, re-attaching the self-view.
        let qt = self.qt_thread();
        crate::bridge::runtime().spawn(async move {
            let cell = current_call();
            let mut guard = cell.lock().await;
            if let Some(call) = guard.as_mut() {
                match call.restart_camera() {
                    Ok(ptr) => {
                        if ptr != 0 {
                            video_registry().lock().unwrap().insert(SELFVIEW_ID.to_string(), ptr);
                            let _ = qt.queue(|mut o| {
                                // Bounce the self-view tile so the QML delegate recreates
                                // and its attachVideo Timer re-binds the new "sink".
                                let cur = o.as_ref().video_tiles().to_string();
                                o.as_mut().set_video_tiles(QString::from(&strip_selfview(&cur)));
                                let cur2 = o.as_ref().video_tiles().to_string();
                                o.as_mut().set_video_tiles(QString::from(&inject_selfview(&cur2)));
                                            let g = *o.as_ref().selfview_gen();
                                            o.as_mut().set_selfview_gen(g.wrapping_add(1));
                            });
                        }
                    }
                    Err(e) => {
                        // Was silently swallowed (`if let Ok`) — camera published
                        // nothing and the user had no idea why (live feedback).
                        eprintln!("[call] camera re-point failed: {e}");
                        let _ = qt.queue(move |mut o| {
                            o.as_mut().set_status(QString::from(
                                "Camera switch failed — try another camera or toggle it off/on",
                            ));
                        });
                    }
                }
            }
        });
    }

    /// Attach the QML tile `id` (GstGLQt6VideoItem) to its gst pipeline + start it on
    /// the render thread. Runs on the Qt GUI thread (QML invokable). Returns true once
    /// the item is realized + attached; QML retries on false.
    pub fn attach_video(self: Pin<&mut Self>, id: &QString) -> bool {
        let id = id.to_string();
        // Self-heal: if the eager VideoAdded GUI closure was missed (a rejoin race did
        // exactly this), build the pipeline now from the stashed track — we ARE on the Qt
        // GUI thread, which create_video_tile requires. Idempotent with the eager path
        // (the stashed track is consumed on first build).
        if !video_registry().lock().unwrap().contains_key(&id) {
            if let Some(ptr) = tinhat_streamer::call::create_video_tile_from_pending(&id) {
                video_registry().lock().unwrap().insert(id.clone(), ptr);
                eprintln!("[call] attach_video: lazily built tile {id} from pending track");
            }
        }
        Self::attach_tile_to(&id, &id)
    }

    /// #9 PiP pop-out: like `attach_video`, but bind tile `tile_id`'s pipeline to the QML
    /// item named `container` (a pop-out window's surface). Returns true once attached; QML
    /// retries on false. Runs on the Qt GUI thread.
    pub fn attach_video_to(self: Pin<&mut Self>, tile_id: &QString, container: &QString) -> bool {
        Self::attach_tile_to(&tile_id.to_string(), &container.to_string())
    }

    /// Shared attach core: bind tile `tile_id`'s pipeline to the QML container named
    /// `container`, REBUILDING the pipeline first when it is already live — that is the
    /// re-point case (PiP pop-out, pop-back, or a re-created grid delegate), and
    /// qml6glsink cannot re-bind a live pipeline to a new item (winsys init is
    /// NULL->READY-only: the popped-out stream rendered a permanently black box).
    /// rebuild_video_tile retires the old pipeline off-thread and returns a fresh one in
    /// NULL, which the normal attach dance then initializes against the container's own
    /// window. Runs on the Qt GUI thread.
    fn attach_tile_to(tile_id: &str, container: &str) -> bool {
        let ptr = video_registry().lock().unwrap().get(tile_id).copied();
        let Some(mut ptr) = ptr else { return false };
        // Only remote tiles are rebuildable; the SELF-VIEW is CallSession's camera
        // pipeline and keeps the legacy attach-as-is path (its existing GL item retains
        // a valid winsys, and its window never changes — the self-view can't pop out).
        if crate::video::is_live(ptr) && tinhat_streamer::call::has_video_tile(tile_id) {
            crate::video::predetach(ptr); // unbind the old item before the old pipeline dies
            match tinhat_streamer::call::rebuild_video_tile(tile_id) {
                Some(new_ptr) => {
                    video_registry().lock().unwrap().insert(tile_id.to_string(), new_ptr);
                    eprintln!("[call] {tile_id}: rebuilt pipeline for re-point -> {container}");
                    ptr = new_ptr;
                }
                None => return false,
            }
        }
        crate::video::attach(ptr, container)
    }

    /// #9 PiP (CPU viewer): start/stop the pop-out viewer tap. Pure pass-through to the
    /// streamer — no pipeline, registry, or GL interaction on this side.
    pub fn pip_start(self: Pin<&mut Self>, tile_id: &QString) -> bool {
        tinhat_streamer::call::pip_tap_start(&tile_id.to_string())
    }

    pub fn pip_stop(self: Pin<&mut Self>, tile_id: &QString) {
        tinhat_streamer::call::pip_tap_stop(&tile_id.to_string());
    }

    /// #9 Pause-hidden: pause/resume every remote tile pipeline. Skips the self-view (our own
    /// local preview, not a decode worth throttling). Runs on the Qt GUI thread.
    pub fn pause_remote_tiles(self: Pin<&mut Self>, paused: bool) {
        {
            let reg = video_registry().lock().unwrap();
            for (id, &ptr) in reg.iter() {
                if id == SELFVIEW_ID {
                    continue;
                }
                // NEVER touch a pipeline still in NULL (not yet attached): driving it to
                // PAUSED/PLAYING before the attach dance binds the widget makes the sink
                // fail its READY transition ("Required property 'widget' not set") and
                // leaves a POISONED gl_api=NONE context — glupload then rejects every
                // buffer and the tile is black for its whole life. Observed live: a
                // window-visibility resume racing a fresh tile's attach. The attach
                // dance is the only thing allowed to take a pipeline out of NULL.
                if !crate::video::is_live(ptr) {
                    continue;
                }
                crate::video::set_paused(ptr, paused);
            }
        }
        // Beyond the local gst pause (which only stops OUR decode), tell the SFU to stop
        // FORWARDING these streams to us — the real bandwidth stop. Publisher and other
        // receivers are unaffected; resuming re-signals every tile (idempotent).
        tinhat_streamer::call::set_window_video_paused(paused);
    }

    pub fn set_window_state(self: Pin<&mut Self>, state: &QString, saver_on: bool) {
        let state = state.to_string();
        let win = tinhat_widgets::lowgpu::WinState::parse(&state);
        // the self-view (a local preview) pauses on its last frame while hidden, or unfocused with the saver on
        let paused = tinhat_widgets::lowgpu::preview_paused(win, saver_on);
        {
            let reg = video_registry().lock().unwrap();
            if let Some(&ptr) = reg.get(SELFVIEW_ID) {
                // never drive a pipeline out of NULL before its attach (see pause_remote_tiles)
                if crate::video::is_live(ptr) {
                    crate::video::set_paused(ptr, paused);
                }
            }
        }
        tinhat_streamer::call::set_window_state(win.as_str(), saver_on);
    }

    pub fn set_popout_tiles(self: Pin<&mut Self>, ids_json: &QString) {
        let ids: Vec<String> = serde_json::from_str(&ids_json.to_string()).unwrap_or_default();
        tinhat_streamer::call::set_popout_tiles(ids);
    }
}

/// Serialize a device list `[(node, label)]` to the JSON the QML pickers parse.
fn enumerate(list: Vec<(String, String)>) -> String {
    let arr: Vec<serde_json::Value> = list
        .into_iter()
        .map(|(node, label)| serde_json::json!({ "node": node, "label": label }))
        .collect();
    serde_json::to_string(&arr).unwrap_or_else(|_| "[]".to_string())
}

/// Resolve the room's active call, mint a token, announce membership + our media key,
/// connect the E2EE Room and publish our mic. Returns the call-event receiver the
/// caller drains to drive the video-tile grid.
/// Leave any active call on app exit (called from main.rs after `app.exec()` returns, i.e.
/// a clean window-close). The load-bearing half is `CallSession::close()` — it sends the
/// LiveKit LeaveRequest so the SFU drops our participant immediately; otherwise a ghost
/// lingers under our `userId:deviceId` identity and can wedge the NEXT rejoin in
/// "connecting…". Then best-effort withdraws our MatrixRTC membership, bounded by a 5s
/// timeout so a dead network can't hang the quit. No QObject access (the engine is gone).
pub async fn leave_on_exit() {
    let taken = current_call().lock().await.take();
    let Some(call) = taken else {
        // A hang-up teardown won the take() and is still in flight. Wait for it (so its SFU
        // LeaveRequest actually lands) instead of racing it to process exit — otherwise we'd
        // orphan a ghost participant. Bounded by main.rs's outer 20s quit timeout.
        let pending = teardown_handle().lock().unwrap().take();
        if let Some(h) = pending {
            let _ = h.await;
        }
        // A join may have PUBLISHED our m.call.member but not yet stored the session into
        // current_call (do_join sets active_call_room right after join_rtc_session) — e.g.
        // quitting during an auto-rejoin's connect. Withdraw that membership too, or peers
        // keep seeing a ghost until the 4h expiry.
        let rid_str = active_call_room().lock().unwrap().take();
        if let (Some(rid_str), Some(client)) = (rid_str, crate::session::client()) {
            if let Ok(rid) = matrix_sdk::ruma::RoomId::parse(&rid_str) {
                if let Some(room) = client.get_room(&rid) {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(5),
                        crate::rtc::leave_rtc_session(&room),
                    )
                    .await;
                    eprintln!("[call] withdrew in-flight join's membership on exit");
                }
            }
        }
        return;
    };
    // close() is internally bounded, but wrap it so a stall can never hang app quit. Phase 1
    // of close() (the synchronous local NULLs that release /dev/video0) runs before the first
    // await, so the camera is freed even if the timeout fires on the network phase.
    if tokio::time::timeout(std::time::Duration::from_secs(10), call.close())
        .await
        .is_err()
    {
        eprintln!("[call] WARN: close() on exit exceeded 10s — quitting anyway");
    }
    *call_keys().lock().unwrap() = None;
    let rid_str = active_call_room().lock().unwrap().take();
    if let (Some(rid_str), Some(client)) = (rid_str, crate::session::client()) {
        if let Ok(rid) = matrix_sdk::ruma::RoomId::parse(&rid_str) {
            if let Some(room) = client.get_room(&rid) {
                let _ = tokio::time::timeout(
                    std::time::Duration::from_secs(5),
                    crate::rtc::leave_rtc_session(&room),
                )
                .await;
            }
        }
    }
    eprintln!("[call] left call on exit");
}

/// Sign-out (bridge.rs end_session): the call ends as a deliberate hang-up (no auto-rejoin brings it back, no join in
/// flight finishes, no pending switch runs), then as on exit (leave_on_exit: the call service told, devices released,
/// the membership withdrawn while the token still works). Bounded like the quit. The call's controls are reset by the
/// shell when the sign-in screen comes back (Main.qml onMLoggedInChanged → leaveCall).
pub async fn leave_for_sign_out() {
    join_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    watch_ledger().session_lost(); // 12.1.7: no recovery or queued join of this account's episode runs
    tinhat_streamer::capture_lease::revoke("signed out"); // Layer 2: every capture still starting stops now
    host_approvals().lock().unwrap().clear();
    *call_started().lock().unwrap() = None;
    auto_rejoins().store(0, std::sync::atomic::Ordering::SeqCst);
    *rejoin_mic_muted().lock().unwrap() = None;
    *pending_switch().lock().unwrap() = None;
    if tokio::time::timeout(std::time::Duration::from_secs(15), leave_on_exit()).await.is_err() {
        eprintln!("[call] WARN: leaving the call at sign-out took over 15 s — signing out all the same");
    }
}

/// 10.1 (TH-CALL-03): the three common join failures in plain words; anything else keeps the
/// raw text (it is still shown, just under a sentence a person can act on).
/// The words after "Couldn't join the call — " (web callrules.ts joinFailWords; shared vectors
/// testvectors/join-fail.json). A36.1: the call service's (lk-jwt-service) own errors get plain words, never its raw text.
pub(crate) fn join_fail_reason(raw: &str) -> String {
    let l = raw.to_ascii_lowercase();
    // (mic-less-join) no microphone, no call: say why and the way out — first, so the capture's own "never started"
    // never reads as a call-server problem
    if let Some(w) = mic_fail_words(&l) {
        w.to_string()
    } else if l.contains("timed out") || l.contains("timeout") || l.contains("deadline") {
        "the call server didn't answer. Check your connection and try again.".to_string()
    } else if l.contains("already") && (l.contains("call") || l.contains("participant") || l.contains("identity")) {
        "you're already in this call on another device.".to_string()
    } else if l.contains("lk-jwt-service http ") {
        if l.contains("lk-jwt-service http 401") || l.contains("lk-jwt-service http 403") {
            "the call server didn't accept your sign-in. Try again in a moment.".to_string()
        } else {
            "the call server had a problem. Try again in a moment.".to_string()
        }
    } else if l.contains("dns") || l.contains("resolve") || l.contains("connection refused") || l.contains("unreachable") || l.contains("network") || l.contains("connect") {
        "couldn't reach the call server. Check your connection and try again.".to_string()
    } else if l.contains("not signed in") {
        "you're not signed in.".to_string()
    } else if l.contains("lk-jwt-service") {
        "the call server had a problem. Try again in a moment.".to_string()
    } else {
        raw.to_string()
    }
}

/// The three microphone failures that stop a join (web callrules.ts MIC_*_WORDS — the same words).
pub(crate) const MIC_DENIED_WORDS: &str = "Tin Hat isn't allowed to use your microphone. Allow microphone access and try again (you can stay muted in the call).";
pub(crate) const MIC_NONE_WORDS: &str = "no microphone was found. Connect one and try again (you can stay muted in the call).";
pub(crate) const MIC_DIDNT_START_WORDS: &str =
    "your microphone didn't start. Allow microphone access or check it's connected, then try again (you can stay muted in the call).";

/// `l` = the lower-cased raw error; None = not a microphone failure. Only the join's mic step ("mic: …") or a text
/// that names the microphone counts (web micFailWords).
fn mic_fail_words(l: &str) -> Option<&'static str> {
    if !l.starts_with("mic:") && !l.contains("microphone") {
        return None;
    }
    let any = |ws: &[&str]| ws.iter().any(|w| l.contains(w));
    if any(&["notallowed", "not allowed", "permission", "denied", "dismissed"]) {
        Some(MIC_DENIED_WORDS)
    } else if any(&["notfound", "not found", "no microphone", "no device", "no audio input"]) {
        Some(MIC_NONE_WORDS)
    } else if any(&["didn't start", "never started", "could not start", "notreadable", "not readable", "notsupported", "not supported"]) {
        Some(MIC_DIDNT_START_WORDS)
    } else {
        None
    }
}

/// Marks a join that stopped for the "hosted elsewhere" sheet (calls round M1): `do_join`'s error is this prefix +
/// the prompt JSON; join_call turns it into `callHostPrompt` instead of a failure.
const HOST_ASK: &str = "\u{1}call-host-ask\u{1}";

/// The (room, call service) pairs the user said "Join" to on the sheet, for this call: auto-rejoin and resume reuse
/// them; a different service (the running call moved while we were away) asks again. Cleared on a deliberate
/// hang-up and at sign-out.
fn host_approvals() -> &'static std::sync::Mutex<std::collections::HashSet<(String, String)>> {
    static A: OnceLock<std::sync::Mutex<std::collections::HashSet<(String, String)>>> = OnceLock::new();
    A.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

/// The call service a join may use under `d` (DESIGN §2.4): own / trusted / an approved ask → the focus;
/// `Err(None)` = ask the user first; `Err(Some(text))` = refused (the call bar's words). Logs `[call-host]` lines the
/// gates read.
fn approve_focus(room_id: &str, d: &crate::callrules::FocusDecision) -> Result<crate::rtc::CallFocus, Option<String>> {
    let adv = d.advertiser.as_deref().unwrap_or("");
    let focus = || crate::rtc::CallFocus {
        service_url: d.service_url.clone().unwrap_or_default(),
        alias: d.alias.clone().unwrap_or_else(|| room_id.to_string()),
    };
    match d.decision {
        "refuse" => {
            let reason = d.reason.unwrap_or("bad-url");
            eprintln!("[call-host] refuse reason={reason} advertiser={adv}");
            Err(Some(crate::callrules::refusal_text(reason).to_string()))
        }
        "ask" => {
            let url = d.service_url.clone().unwrap_or_default();
            let host = d.host.clone().unwrap_or_default();
            if host_approvals().lock().unwrap().contains(&(room_id.to_string(), url)) {
                eprintln!("[call-host] approved for this call host={host} advertiser={adv}");
                Ok(focus())
            } else {
                eprintln!("[call-host] ask host={host} advertiser={adv}");
                Err(None)
            }
        }
        other => {
            if other == "trusted" {
                eprintln!("[call-host] trusted host={} advertiser={adv}", d.host.as_deref().unwrap_or(""));
            }
            Ok(focus())
        }
    }
}

/// [`approve_focus`] for paths without a sheet (the standalone share): an unapproved foreign host is refused.
pub(crate) fn approved_focus(room_id: &str, d: &crate::callrules::FocusDecision) -> Result<crate::rtc::CallFocus, String> {
    approve_focus(room_id, &crate::callrules::apply_foreign_policy(d.clone()))
        .map_err(|e| e.unwrap_or_else(|| "This call runs on another server — join it from the call bar first.".to_string()))
}

/// The sheet's JSON for `callHostPrompt`: `{room, host, serviceUrl, advertiser, advertiserName, words:{…}}`.
async fn host_prompt_json(client: &matrix_sdk::Client, room: &matrix_sdk::Room, d: &crate::callrules::FocusDecision) -> String {
    let adv = d.advertiser.clone().unwrap_or_default();
    let mut name = String::new();
    if let Ok(uid) = matrix_sdk::ruma::UserId::parse(adv.as_str()) {
        if let Ok(Some(m)) = room.get_member_no_sync(&uid).await {
            name = m.display_name().unwrap_or("").to_string();
        }
    }
    let me = client.user_id().map(|u| u.to_string()).unwrap_or_default();
    let host = d.host.clone().unwrap_or_default();
    serde_json::json!({
        "room": room.room_id().as_str(),
        "host": host,
        "serviceUrl": d.service_url.clone().unwrap_or_default(),
        "advertiser": adv,
        "advertiserName": name,
        "words": crate::callrules::host_sheet_words(&host, &me, &name, &adv),
    })
    .to_string()
}

/// The lab's answer to the call-host sheet (`join` | `always` | anything else = cancel), read from
/// `TINHAT_TEST_CALL_HOST` — ONLY in a `--features lab-call-host` build (build.rs refuses that feature in a release;
/// without it the variable is never read and its name isn't in the binary). Always None in a normal build: the user
/// answers the sheet.
/// The echo-cancellation bench toggle (aec-first-join rig): the file whose appearance flips AEC off/on once, read from
/// `TINHAT_BENCH_AEC_TOGGLE_FILE` — ONLY in a `--features bench-aec` build (build.rs refuses that feature in a release;
/// without it the variable is never read and its name isn't in the binary).
#[cfg(feature = "bench-aec")]
fn bench_aec_toggle_file() -> Option<String> {
    std::env::var("TINHAT_BENCH_AEC_TOGGLE_FILE").ok().filter(|s| !s.is_empty())
}
#[cfg(not(feature = "bench-aec"))]
fn bench_aec_toggle_file() -> Option<String> {
    None
}

#[cfg(feature = "lab-call-host")]
fn lab_call_host_answer() -> Option<String> {
    std::env::var("TINHAT_TEST_CALL_HOST").ok().filter(|a| !a.is_empty())
}
#[cfg(not(feature = "lab-call-host"))]
fn lab_call_host_answer() -> Option<String> {
    None
}

/// Lab only: the GUI self-test (`TINHAT_GUI_AUTOJOIN` set) in a lab build answers the sheet ([`lab_call_host_answer`]).
fn gui_test_call_host_answer() -> Option<String> {
    let auto = std::env::var("TINHAT_GUI_AUTOJOIN").unwrap_or_default();
    if auto.is_empty() {
        return None;
    }
    lab_call_host_answer()
}

/// Lab only (`headless_join`, the gates' native peer): answer the sheet without a window in a lab build
/// ([`lab_call_host_answer`]); a normal build cancels (nothing is requested).
async fn headless_host_answer(client: &matrix_sdk::Client, room_id: &str, prompt: &str) -> bool {
    let answer = lab_call_host_answer().unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(prompt).unwrap_or_default();
    let url = v["serviceUrl"].as_str().unwrap_or("").to_string();
    let host = v["host"].as_str().unwrap_or("").to_string();
    eprintln!("[call-host] headless answer {answer:?} host={host}");
    match answer.as_str() {
        "always" => {
            if let Err(e) = crate::rtc::set_call_host(client, &host, true).await {
                eprintln!("[call-host] couldn't save {host} as trusted: {e}");
            }
            host_approvals().lock().unwrap().insert((room_id.to_string(), url));
            true
        }
        "join" => {
            host_approvals().lock().unwrap().insert((room_id.to_string(), url));
            true
        }
        _ => false,
    }
}

async fn do_join(
    room_id: &str,
    start_muted: bool,
    my_gen: u64,
    watch: bool,
) -> Result<UnboundedReceiver<CallEvent>, String> {
    let client = crate::session::client().ok_or_else(|| "Not signed in".to_string())?;
    let rid = matrix_sdk::ruma::RoomId::parse(room_id).map_err(|e| format!("bad room id: {e}"))?;
    let room = client
        .get_room(&rid)
        .ok_or_else(|| "Room not found".to_string())?;
    let _joining = JoiningMark::set(my_gen, room_id); // peers' keys for this room count from here (key_intake_room)
    dump_memberships(&room).await; // ground-truth: what membership format peers use



    // Calls round M1 (DESIGN §2): join the running call's service (the oldest live membership's) or START a call on
    // our server's own service — but judge it first, before any token leaves: own / trusted go ahead, another host
    // asks the user (the sheet; nothing is requested until they say Join), a bad address is refused. Never falls
    // back to our own service for a running call (that would split it).
    let decision = crate::callrules::apply_foreign_policy(
        crate::rtc::focus_decision_for(&client, &room).await.map_err(|e| format!("call lookup failed: {e}"))?,
    );
    let focus = match approve_focus(room_id, &decision) {
        Ok(f) => f,
        Err(Some(refused)) => return Err(refused),
        Err(None) => return Err(format!("{HOST_ASK}{}", host_prompt_json(&client, &room, &decision).await)),
    };
    if !decision.call {
        eprintln!("[call] no active call — starting one on the server's call service ({})", focus.service_url);
    }
    // Calls are ALWAYS end-to-end encrypted. Guest calls (0.8.5) no longer
    // divert the call into an unencrypted named LiveKit room: a browser guest now gets
    // a temporary Matrix account and joins THIS call like anyone else, so there is no
    // second room for anyone to sit alone in and nothing to switch encryption off for.
    let e2ee = true;
    // Seed the "is a browser watching?" flag before anything is published, so
    // the first share picks the right codec instead of waiting for the periodic scan.
    {
        let others = crate::rtc::non_native_call_members(&room).await;
        tinhat_streamer::call::set_browser_peers_present(!others.is_empty());
        if !others.is_empty() {
            eprintln!("[call] non-native peers already in call: {others:?} (share codec = H.264)");
        }
    }
    // Bounded: lk-jwt-service is reached with a client that has no timeout of its own, and a
    // join stalled here is exactly the attempt that later resumes and tramples a NEWER
    // call (Astra review 2026-09-21, finding 5).
    // A watch join: the server's subscribe-only Watch token (the SFU refuses any publish from it, WATCH-LEASE/DESIGN.md
    // §1), only from this server's own call service, never a normal token instead.
    if watch && decision.decision != "own" {
        return Err(crate::livekit::WATCH_NOT_HERE_TEXT.to_string());
    }
    let sfu = match tokio::time::timeout(std::time::Duration::from_secs(20), async {
        if watch {
            crate::livekit::request_watch_config(&client, &focus.service_url, &focus.alias).await
        } else {
            crate::livekit::request_sfu_config(&client, &focus.service_url, &focus.alias).await
        }
    })
    .await
    {
        Ok(r) => r?,
        Err(_) => return Err("lk-jwt-service request timed out (20s)".to_string()),
    };
    // Finding 5 checkpoints: `my_gen` is bumped by any later leave_call/join_call. From here
    // on every step that touches SHARED call state re-checks it first, so a superseded
    // attempt stands down instead of closing the newer call's session, republishing a
    // stale membership, overwriting call keys or publishing its microphone.
    if join_gen_stale(my_gen) {
        return Err("superseded while fetching the SFU config".to_string());
    }

    // Close any leftover session FIRST — before we publish our membership, and long
    // before connect registers the new keyring. Two reasons it must be here and not
    // later: (a) close() clears the buffered peer keys, and the moment our membership
    // lands peers start pushing us theirs — closing after that publish would discard
    // exactly the keys the rejoin needs; (b) close() used to clear the NEW session's
    // keyring registration outright (now also generation-guarded, as a belt).
    if let Some(old) = current_call().lock().await.take() {
        eprintln!("[call] closing leftover session before rejoin");
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), old.close()).await;
    }
    if join_gen_stale(my_gen) {
        return Err("superseded before publishing the membership".to_string());
    }

    // Publish our m.call.member with real retries. Peers pick to-device key recipients
    // straight from these memberships — an unpublished membership makes us invisible to
    // EC key distribution in BOTH directions (we hear static, they hear silence), so a
    // one-shot "warning" here was a whole-call failure. If all attempts fail, keep
    // retrying in the background until it lands or the call ends.
    {
        let mut mem_ok = false;
        for (attempt, backoff_ms) in [0u64, 1_000, 3_000].into_iter().enumerate() {
            if backoff_ms > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
            }
            let Some(published) = publish_membership_locked(&room, &focus.service_url, my_gen).await else {
                break; // superseded: the check below stands down
            };
            match published {
                Ok(()) => {
                    mem_ok = true;
                    break;
                }
                Err(e) => eprintln!("[call] membership publish attempt {} failed: {e}", attempt + 1),
            }
        }
        if !mem_ok && !join_gen_stale(my_gen) {
            eprintln!("[call] membership NOT published after 3 attempts — peers can't key us; retrying in background");
            let room = room.clone();
            let svc = focus.service_url.clone();
            let rid = room_id.to_string();
            crate::bridge::runtime().spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    if active_call_room().lock().unwrap().as_deref() != Some(rid.as_str()) {
                        break;
                    }
                    let Some(published) = publish_membership_locked(&room, &svc, my_gen).await else {
                        break; // superseded
                    };
                    match published {
                        Ok(()) => {
                            // The call may have ENDED while that request was in flight —
                            // leave's withdrawal would then already have run, and this
                            // publish would resurrect our membership as a 4h ghost that
                            // peers keep showing (and keying). Compensate immediately.
                            if active_call_room().lock().unwrap().as_deref() != Some(rid.as_str()) {
                                eprintln!("[call] membership retry landed after the call ended — withdrawing");
                                withdraw_own_membership(&room, my_gen).await;
                            } else {
                                eprintln!("[call] membership published on background retry");
                            }
                            break; // the 60s key re-announce loop covers the key from here
                        }
                        Err(e) => eprintln!("[call] membership background retry failed: {e}"),
                    }
                }
            });
        }
    }
    // Superseded (Hang Up, or a newer join) while the membership was being published: stand down
    // BEFORE claiming active_call_room — the check further down compares against that value, so
    // once we had written our own room there it could never withdraw, and a hang-up during the
    // publish (which includes the power-level step and its echo wait, foreign-room round) left
    // a 4h ghost membership. Withdrawn only if a newer attempt isn't claiming this room.
    if join_gen_stale(my_gen) {
        withdraw_own_membership(&room, my_gen).await;
        return Err("superseded while publishing the membership".to_string());
    }
    // Our m.call.member is now (best-effort) PUBLISHED: record the room immediately so
    // leave_on_exit can withdraw it even if the app quits before this join finishes
    // (current_call is only set at the very end). Failure paths below clear it.
    set_active_call(Some(room_id.to_string()));
    *active_focus_url().lock().unwrap() = Some(focus.service_url.clone()); // Pad: republish_membership()

    // Refresh our MatrixRTC membership before EC's 4h expiry lapses, so peers keep
    // enumerating us as a key recipient (and re-send rotations) on long calls. Ends
    // when the call closes (current_call cleared) OR when a same-room rejoin
    // supersedes this join (join_gen check — the room-id/current_call guards alone
    // are blind to leave+rejoin of the SAME room, so the old loop survived it and
    // every long call after a rejoin carried PAIRED 30-min refreshes, each pair
    // triggering a synchronized web-peer key-rotation storm; seen in field logs).
    {
        let room = room.clone();
        let svc = focus.service_url.clone();
        let rid = room_id.to_string();
        crate::bridge::runtime().spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(30 * 60)).await;
                // Scoped to THIS call, not "any call": an "is a call active?" check alone
                // kept the loop alive across room switches — a later tick then re-minted a
                // ghost m.call.member for a room we LEFT (and announced the CURRENT call's
                // media key to it). The current_call check stays: teardown clears
                // active_call_room only AFTER its bounded close/leave (up to ~12s later).
                let call_gone = current_call().lock().await.is_none();
                let room_switched =
                    active_call_room().lock().unwrap().as_deref() != Some(rid.as_str());
                if call_gone || room_switched || join_gen_stale(my_gen) {
                    break;
                }
                let Some(refreshed) = publish_membership_locked(&room, &svc, my_gen).await else {
                    break; // superseded while waiting for the lock
                };
                match refreshed {
                    Ok(()) => {
                        eprintln!("[call] membership refreshed");
                        // Re-announce our (unchanged) media key too, so a peer who missed the
                        // original to-device delivery and won't re-fire ParticipantJoined (they
                        // were already connected) can still decrypt us. Idempotent: same
                        // index+key, so already-keyed peers are unaffected.
                        if let Some((gen, keys)) = current_keys().filter(|(g, _)| *g == my_gen) {
                            let _ = gen;
                            if let Some(c) = crate::session::client() {
                                let uid = c.user_id().map(|u| u.to_string()).unwrap_or_default();
                                let did = c.device_id().map(|d| d.to_string()).unwrap_or_default();
                                announce_key_to_members(&c, &room, &uid, &did, &keys, None, Some(my_gen)).await;
                            }
                        }
                    }
                    Err(e) => eprintln!("[call] membership refresh failed: {e}"),
                }
            }
        });
    }

    // Superseded after our membership landed: don't mint/publish a key or set
    // the call keys (they would belong to the newer attempt). The membership in THIS
    // room is withdrawn only if the newer attempt is not (yet) claiming this room.
    if join_gen_stale(my_gen) {
        withdraw_own_membership(&room, my_gen).await;
        return Err("superseded after publishing the membership".to_string());
    }
    let device_id = client.device_id().map(|d| d.to_string()).unwrap_or_default();
    let user_id = client.user_id().map(|u| u.to_string()).unwrap_or_default();
    let identity = format!("{user_id}:{device_id}");
    // Mint a fresh key at an ADVANCING index (persisted): re-minting at a fixed index 0
    // made every rejoin collide with our previous key in every peer's (identity,index)
    // tracking — web EC's OutdatedKeyFilter could silently discard the fresh key and our
    // own room poll could stomp it. A never-before-used index has no history anywhere.
    let key_index = crate::e2ee_keys::advance_persisted_key_index();
    let (key, _) = crate::e2ee_keys::make_sender_key();
    // The ROOM-EVENT key mirror is retired (2026-09-21). It was a plaintext leak in
    // unencrypted rooms (Astra review, finding 3) and, in encrypted rooms, every mirror
    // landed on the server as `m.room.encrypted` — a type no push rule can quiet — so a
    // long call chimed every participant every 15 minutes (field report). EC
    // never read it; Tin Hat peers get our key over encrypted to-device below, on every
    // peer join, and every steady-loop tick.
    // Never start a call already flagged away to peers (leave/quit/crash while BRB was on
    // leaves the state event set — clear_intent only resets the local atomic).
    crate::afk_ctl::clear_stale_away(&room).await;
    // Stash our key for peer-join re-announces, and announce it NOW over ENCRYPTED
    // to-device to peers already in the call (EC's ToDeviceKeyTransport ignores the room
    // event above). A peer that joins LATER is covered by the ParticipantJoined re-announce
    // and the rotation driver's newcomer sends. M2: the planner starts here with the set we key now.
    {
        let r = crate::rtc::key_recipients_now(&room, &user_id, &device_id, &[]).await;
        // superseded during that read: the keys slot belongs to the newer join
        if join_gen_stale(my_gen) {
            withdraw_own_membership(&room, my_gen).await;
            return Err("superseded before setting the call keys".to_string());
        }
        let (planner, _announce) = crate::callrules::Planner::start(key_index, crate::rtc::now_ms_pub(), &r.ids);
        *call_keys().lock().unwrap() = Some(CallKeys {
            gen: my_gen,
            room: room_id.to_string(),
            cur: (key, key_index),
            pending: None,
            planner,
            sfu_gone: crate::callrules::SfuGone::default(),
            sfu_epoch: std::collections::HashMap::new(),
            connected: false,
            loading_members: false,
            switch_owed: false,
            resend: crate::callrules::ResendBook::default(),
        });
    }
    {
        let rep = announce_key_to_members(&client, &room, &user_id, &device_id, &[(key, key_index)], None, Some(my_gen)).await;
        if !rep.failed.is_empty() {
            schedule_resends(&client, &room, &user_id, &device_id, my_gen, tokio::time::Instant::now());
        }
    }

    // (Any leftover session was closed at the top of do_join, BEFORE the membership
    // publish — see the comment there: closing it here would wipe the peer keys that
    // arrive the instant our membership lands.)

    // Bound the connect so a stale call (a ghost participant left by a previous unclean
    // exit) can't wedge us in "connecting…" forever — fail out so the user can just retry
    // (by which point the SFU has usually timed the ghost out) instead of leave+restart.
    let (mut call, rx) = match tokio::time::timeout(
        std::time::Duration::from_secs(15),
        CallSession::connect_opts(&sfu.url, &sfu.jwt, &identity, key, key_index, e2ee),
    )
    .await
    {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => {
            // connect() may have set the shared "in a call" globals before failing, and
            // the membership was already published — clean both up (else: soundboard
            // "in a call" against a dead room + a ghost participant for peers).
            // UNLESS superseded: then the globals, the membership state key and
            // active_call_room all belong to the NEWER join — destroying them here was
            // the 2026-08-19 zombie-call bug.
            if join_gen_stale(my_gen) {
                eprintln!("[call] stale join (gen {my_gen}) failed late — skipping cleanup, a newer join owns the call state");
                return Err(format!("connect (superseded): {e}"));
            }
            tinhat_streamer::abandon_partial_connect();
            withdraw_own_membership(&room, my_gen).await;
            set_active_call(None);
            return Err(format!("connect: {e}"));
        }
        Err(_) => {
            if join_gen_stale(my_gen) {
                eprintln!("[call] stale join (gen {my_gen}) timed out — skipping cleanup, a newer join owns the call state");
                return Err("connect timed out (superseded)".to_string());
            }
            tinhat_streamer::abandon_partial_connect();
            withdraw_own_membership(&room, my_gen).await;
            set_active_call(None);
            return Err("the call didn't connect within 15 seconds — try again".to_string());
        }
    };
    // RBAC (§5.4 "own state"): if the call room's `dev.tinhat.call.moderation` says a
    // moderator muted me, join WITHOUT a mic track — the streamer marks me server-muted (mic
    // button locked, soundboard refused) until an `unmute` packet / the SFU says otherwise,
    // and a present moderator's client re-enforces the SFU side on our ParticipantJoined.
    // One owner of the microphone: a running voice note ends here, also on a join that publishes no mic (server-muted).
    // (not for an attempt that was cancelled meanwhile: it would stop a recording started since)
    if !join_gen_stale(my_gen) {
        let _ = tokio::task::spawn_blocking(tinhat_streamer::voicenote::release_for_call).await;
    }
    let mic_result = match crate::moderation::read_muted_by(room_id, &user_id).await {
        Some(by) => {
            refresh_call_names(room_id).await; // so "muted by <name>" resolves at once
            let by_name = name_for_mxid(&by);
            eprintln!("[moderation] room state says {by:?} muted me — joining without a mic track");
            tinhat_streamer::set_server_muted_from_state(&by, &by_name);
            Ok(())
        }
        None => {
            // Last checkpoint before our microphone goes on the air: a superseded attempt
            // must not publish it at all (finding 5's "briefly live mic").
            if join_gen_stale(my_gen) {
                eprintln!("[call] join (gen {my_gen}) superseded before the mic publish — closing this session");
                call.close().await;
                return Err("superseded by a newer join".to_string());
            }
            // PAD-PHONE Step B (clients round 2 #2): the roster is known (connect seeded every participant's
            // publications): a Pad Mic of my person transmitting there = this mic publishes MUTED
            let barrier = !start_muted && !phone_view().live.is_empty();
            JOIN_BARRIER_MUTED.store(barrier, std::sync::atomic::Ordering::SeqCst);
            if barrier {
                eprintln!("[pad] my phone is transmitting in this call — joining with the mic muted");
            }
            call.publish_mic_muted(start_muted || barrier).await
        }
    };
    if let Err(e) = mic_result {
        // connect() set the streamer's aux_participant; if mic publish fails the CallSession is
        // dropped WITHOUT close(), so clear it here (else a stale dead participant clone lingers
        // until the next join). current_call is never set on this path, so the soundboard still
        // correctly no-ops, but we clear defensively so nothing half-built leaks. close() does
        // not withdraw the already-published membership — do that explicitly (ghost otherwise).
        call.close().await;
        // Only clean the shared state if this attempt still owns it (see the connect
        // arms above). Closing OUR OWN session is always correct.
        if !join_gen_stale(my_gen) {
            withdraw_own_membership(&room, my_gen).await;
            set_active_call(None);
        }
        return Err(format!("mic: {e}"));
    }
    // Superseded while connecting: storing this session would clobber (and silently
    // drop, un-closed) the newer attempt's session in current_call. Close ours and
    // stand down; the membership state key already belongs to the newer attempt.
    if join_gen_stale(my_gen) {
        eprintln!("[call] join (gen {my_gen}) superseded during connect — closing this session");
        call.close().await;
        return Err("superseded by a newer join".to_string());
    }
    let cell = current_call();
    // (Any leftover session was already closed BEFORE connect — see above.)
    *cell.lock().await = Some(call);
    set_active_call(Some(room_id.to_string())); // for leave-on-exit
    // M2: our SFU room is up — call-server departures count from here; the rotation driver runs for this call
    rotation_connected(room_id, true);
    crate::bridge::runtime().spawn(rotation_driver(room.clone(), my_gen));
    // Steady key re-announce: every 60s, re-send our (unchanged) media key over encrypted
    // to-device to every live call-member device, and mirror it as a room event every 15th
    // tick (see below — the delivery-critical room mirrors are event-driven now, so this
    // one is a lost-in-flight backstop). This is the safety net for every one-shot
    // announce failure mode — a device
    // that wasn't resolvable yet (keys_query lag), membership sync lag past the ladder's
    // 30s horizon, a lost to-device message, or a web client that fell back to the
    // room-only key transport (it permanently IGNORES to-device keys from then on).
    // Idempotent: identical bytes at the same index — receivers just overwrite.
    {
        let room = room.clone();
        let rid = room_id.to_string();
        crate::bridge::runtime().spawn(async move {
            let mut tick: u64 = 0;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(60)).await;
                if current_call().lock().await.is_none()
                    || active_call_room().lock().unwrap().as_deref() != Some(rid.as_str())
                {
                    break;
                }
                // A fast leave+rejoin of the SAME room is a new join generation; the rejoin's own
                // loop owns it from there — this stale loop must stand down, not race it. (Keyed on the
                // generation, not the key: a rotation swaps the key inside this call; the keys are read afresh.)
                if join_gen_stale(my_gen) {
                    break;
                }
                let Some((_, keys)) = current_keys().filter(|(g, _)| *g == my_gen) else { break };
                let Some(c) = crate::session::client() else { break };
                let uid = c.user_id().map(|u| u.to_string()).unwrap_or_default();
                let did = c.device_id().map(|d| d.to_string()).unwrap_or_default();
                announce_key_to_members(&c, &room, &uid, &did, &keys, None, Some(my_gen)).await;
                tick += 1;
                // No room-event mirror any more (retired 2026-09-21, see do_join): the
                // to-device re-announce above is the whole transport. Those mirrors landed
                // in the TIMELINE forever (one room: 2265 of its last 2400 events)
                // and, encrypted, rang every peer's notifier every 15 minutes of a call.
            }
        });
    }
    // One-shot self-heal for the join-time "static mic": the capture feeder flags either
    // heavy audiorate corrections (gross timeline breaks) OR feeder-visible damage
    // (post-prime underruns / duplicate-frame concealment — the class audiobuffersplit's
    // re-timestamping hides from audiorate, which is why the r129 corrections-only
    // detector never fired) in its first seconds. A capture rebuild — the same thing the
    // RNNoise toggle does, which users discovered fixes it manually — clears it. Checked
    // twice early, loudly logged. restart_mic reuses the published track/source, so mute
    // state and E2EE are untouched. The stable-delivery priming gate in the feeder should
    // keep the garble from ever reaching peers; this heal is the backstop.
    {
        let rid = room_id.to_string();
        crate::bridge::runtime().spawn(async move {
            // CALL-LIFETIME healer (was a two-shot at +3s/+8.5s): the feeder now flags
            // BOTH the join-time cold-node signature AND mid-call stalls (a primed
            // capture that stops delivering — the "his mic just died until he toggled
            // something" class). start_mic_capture clears the flag on every fresh
            // capture, so a consumed flag is always about the CURRENT one; a persisting
            // fault re-raises it.
            //
            // Rebuild spacing uses EXPONENTIAL BACKOFF (5s → 10s → … → 5min) rather than
            // a lifetime cap: a device that dies and stays dead (USB unplug, dock reset)
            // would burn a fixed budget in the first minute and then never heal again
            // when it came back. Backoff bounds the rebuild rate the same way while
            // keeping the healer alive for the whole call, and it RESETS after a
            // sustained-healthy stretch so a later, unrelated fault heals promptly.
            let mut backoff = std::time::Duration::from_secs(5);
            let mut last_heal: Option<std::time::Instant> = None;
            let mut heals: u32 = 0;
            // 0.8.29: rebuilds taken WITHOUT backoff because the previous chain
            // never primed (the streamer already blocked its rung). Bounded per call.
            let mut fast_heals: u32 = 0;
            // Locally-latched "a heal is owed". The flag MUST be latched rather than
            // re-read later: the early-window watch stops raising it after +8s, so a
            // flag consumed-and-discarded during backoff cost an extra ~18s of dead mic
            // waiting for the slow rolling-window detector to re-raise it (a field
            // incident: 28s to heal instead of ~10s).
            let mut heal_pending = false;
            // One-shot AEC recovery: the Windows mic builder drops echo-cancel from the
            // chain when webrtcdsp can't bind its reference probe mid-rebind ("mic
            // beats AEC"). Nothing retried before, so the user ran echo-cancel-free for
            // the rest of the call with no indication (a field report). One delayed
            // rebuild re-attaches AEC once the tap has settled; if the probe is still
            // broken the builder falls back again and we stop (single retry per call).
            let mut aec_retry_at: Option<std::time::Instant> = None;
            let mut aec_retried = false;
            let mut last_ensure: Option<std::time::Instant> = None;
            tinhat_streamer::call::ec_rebind_reset(); // 10.5.2: the echo-reference follower is per call
            // Bench hook (aec-first-join rig): once the file named by `TINHAT_BENCH_AEC_TOGGLE_FILE` appears,
            // echo cancellation is flipped off and back on once, exactly as the Settings toggle does.
            // `--features bench-aec` only (build.rs refuses it in a release): otherwise always None.
            let bench_toggle_file = bench_aec_toggle_file();
            let mut bench_toggled = false;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                // Same guards as the key loops: a fast leave+rejoin of the SAME room
                // gets its own healer, so this one must stand down rather than fight it
                // (the room id alone is identical across a rejoin).
                if active_call_room().lock().unwrap().as_deref() != Some(rid.as_str())
                    || join_gen_stale(my_gen)
                    || current_call().lock().await.is_none()
                {
                    break;
                }
                if !bench_toggled && bench_toggle_file.as_deref().map(|f| std::path::Path::new(f).exists()).unwrap_or(false) {
                    bench_toggled = true;
                    let cell = current_call();
                    let mut guard = cell.lock().await;
                    // (Astra) only this healer's call: re-checked under the call lock
                    let mine = active_call_room().lock().unwrap().as_deref() == Some(rid.as_str()) && !join_gen_stale(my_gen);
                    if let Some(call) = guard.as_mut().filter(|_| mine) {
                        for on in [false, true] {
                            eprintln!("[bench] echo cancellation toggled {}", if on { "ON" } else { "OFF" });
                            tinhat_streamer::set_aec_enabled(on);
                            if let Err(e) = call.apply_aec() {
                                eprintln!("[bench] apply_aec failed: {e}");
                            }
                        }
                    }
                    continue;
                }
                if tinhat_streamer::call::take_aec_fallback() && !aec_retried {
                    aec_retry_at =
                        Some(std::time::Instant::now() + std::time::Duration::from_secs(10));
                }
                if aec_retry_at.map(|t| std::time::Instant::now() >= t).unwrap_or(false) {
                    aec_retry_at = None;
                    aec_retried = true;
                    let cell = current_call();
                    let mut guard = cell.lock().await;
                    if let Some(call) = guard.as_mut() {
                        eprintln!("[aec] retrying the echo-cancel mic chain after the earlier fallback");
                        if let Err(e) = call.restart_mic() {
                            eprintln!("[aec] retry rebuild failed: {e}");
                        }
                    }
                    continue;
                }
                // 10.5.2 (echo cancellation only worked well when the outputs were selected
                // explicitly): the automatic echo reference follows where the call ACTUALLY plays — a
                // volume-applet move, a remembered route, a default change, headset ↔ speakers. The look
                // is a few pactl round-trips, so it runs off the async workers; a rebind re-plans the
                // reference and rebuilds the mic (apply_aec), exactly like an output pick does.
                if tokio::task::spawn_blocking(tinhat_streamer::call::ec_rebind_wanted).await.unwrap_or(false) {
                    // (Astra) the look took a moment: act only if this is still the same call
                    let same_call = || {
                        active_call_room().lock().unwrap().as_deref() == Some(rid.as_str())
                            && !join_gen_stale(my_gen)
                    };
                    if same_call() {
                        let cell = current_call();
                        let mut guard = cell.lock().await;
                        if let Some(call) = guard.as_mut().filter(|_| same_call()) {
                            if let Err(e) = call.apply_aec() {
                                eprintln!("[aec] rebinding the echo reference failed: {e}");
                            }
                        }
                    }
                    continue;
                }
                // 10.5 (audio review #5): the mic we mean to have is not published at all (a failed
                // AGC/NS re-publish left no handle) — publish it again, every 10 s until it takes.
                // Bounded (Astra 2026-09-22 #1): this holds the call mutex, which hang-up needs before its
                // own timeout starts — a publish waiting on the SDK's reconnect must not hold it for long;
                // and while the link is down there is nothing to publish into.
                if tinhat_streamer::mic_wanted()
                    && !tinhat_streamer::hear::reconnecting()
                    && last_ensure.map(|t| t.elapsed() >= std::time::Duration::from_secs(10)).unwrap_or(true)
                {
                    let cell = current_call();
                    let mut guard = cell.lock().await;
                    if let Some(call) = guard.as_mut() {
                        if !call.has_mic() {
                            last_ensure = Some(std::time::Instant::now());
                            match tokio::time::timeout(std::time::Duration::from_secs(6), call.ensure_mic()).await {
                                Ok(Ok(true)) => eprintln!("[mic-heal] the mic is published again"),
                                Ok(Ok(false)) => {}
                                Ok(Err(e)) => eprintln!("[mic-heal] publishing the mic again failed: {e:#} — retrying in 10 s"),
                                Err(_) => eprintln!("[mic-heal] publishing the mic again took over 6 s — retrying in 10 s"),
                            }
                            continue;
                        }
                    }
                }
                if tinhat_streamer::take_mic_capture_unhealthy() {
                    heal_pending = true;
                }
                // 10.5 (audio review #2c): a capture that is DOWN (every rebuild chain failed after
                // the old capture was retired) has no feeder left to re-raise the flag — so the
                // silence below is not "clean", and the request must survive until something captures.
                let down = tinhat_streamer::mic_capture_down();
                if down {
                    heal_pending = true;
                }
                // 0.8.29: a latch is only worth acting on while the fault is STILL
                // being observed. The streamer stamps every raise (a stall re-raises every
                // 10 ms, a degraded capture every 10 s window); nothing re-raised for
                // CLEAN_S seconds means the capture has been clean that long — drop the
                // request instead of tearing down a healthy capture. (A field log: heal 7
                // destroyed 299 s of flawless audio on a latch five minutes old, the
                // replacement never primed, and the 300 s backoff left him mute.)
                const CLEAN_S: u64 = 25;
                let bad_age = tinhat_streamer::mic_capture_bad_age();
                let still_bad = bad_age.map(|a| a.as_secs() < CLEAN_S).unwrap_or(false);
                if heal_pending && !still_bad && !down {
                    eprintln!(
                        "[mic-heal] dropping a stale heal request — the capture has been clean for {} s",
                        bad_age.map(|a| a.as_secs()).unwrap_or(0)
                    );
                    heal_pending = false;
                }
                // Backoff reset on sustained health — evaluated UNCONDITIONALLY. It used to
                // sit behind `if !heal_pending`, unreachable while a latch was held through
                // a backoff, so the backoff could only ever grow.
                if !still_bad && last_heal.map(|t| t.elapsed().as_secs() > 120).unwrap_or(false) {
                    backoff = std::time::Duration::from_secs(5);
                    last_heal = None;
                }
                // A rebuilt chain that never delivered a single buffer is a dead chain, not a
                // hiccup: the streamer has already blocked its rung, so rebuild NOW (bounded
                // per call) instead of waiting out a backoff with a silent mic.
                let never_primed = tinhat_streamer::take_mic_never_primed();
                if never_primed && fast_heals < 3 && !tinhat_streamer::mic_capture_primed() {
                    fast_heals += 1;
                    heal_pending = true;
                    // 10.0.3: two pipewiresrc chains that never delivered a buffer inside the
                    // Flatpak = the runtime's PipeWire plugin cannot read this source; the third
                    // rebuild captures through PulseAudio-compat instead (same node, same name).
                    // 10.0.6: symmetric — whichever audio API the dead captures used, the next
                    // rebuild tries the other one (PulseAudio-compat <-> native PipeWire).
                    if fast_heals >= 2 && tinhat_streamer::in_flatpak_sandbox() {
                        if !tinhat_streamer::pulse_head_wanted() {
                            tinhat_streamer::prefer_native_audio().store(false, std::sync::atomic::Ordering::Relaxed);
                            tinhat_streamer::prefer_pulse_mic().store(true, std::sync::atomic::Ordering::Relaxed);
                            eprintln!("[mic-heal] two PipeWire captures never delivered a buffer inside the Flatpak — the next rebuild uses the PulseAudio path (pulsesrc)");
                        } else if !tinhat_streamer::prefer_native_audio().load(std::sync::atomic::Ordering::Relaxed) {
                            tinhat_streamer::prefer_native_audio().store(true, std::sync::atomic::Ordering::Relaxed);
                            eprintln!("[mic-heal] two PulseAudio-compat captures never delivered a buffer inside the Flatpak — the next rebuild uses native PipeWire (pipewiresrc)");
                        }
                    }
                    tinhat_streamer::pw_snapshot("mic never primed");
                    eprintln!(
                        "[mic-heal] the last capture never primed — rebuilding on the next rung \
                         without waiting out the backoff ({fast_heals}/3)"
                    );
                } else if !heal_pending {
                    continue;
                } else if last_heal.map(|t| t.elapsed() < backoff).unwrap_or(false) {
                    continue; // too soon; the latch stays until the backoff expires or it goes stale
                }
                let cell = current_call();
                let mut guard = cell.lock().await;
                if let Some(call) = guard.as_mut() {
                    heals += 1;
                    last_heal = Some(std::time::Instant::now());
                    heal_pending = false; // this latch is spent; a persisting fault re-raises
                    eprintln!(
                        "[mic-heal] rebuilding mic capture (heal {heals}, next retry ≥{}s)",
                        backoff.as_secs()
                    );
                    if let Err(e) = call.restart_mic() {
                        eprintln!("[mic-heal] rebuild failed: {e}");
                    }
                    // Cap 60 s (was 300): with the stale-latch guard above a rebuild can no
                    // longer hit a healthy capture, so a long lockout buys nothing.
                    if !never_primed {
                        backoff = (backoff * 2).min(std::time::Duration::from_secs(60));
                    }
                }
            }
        });
    }
    Ok(rx)
}

/// Best-effort, bounded withdrawal of our m.call.member — for do_join failure paths that
/// run AFTER the membership publish: without it a failed join leaves a ghost participant
/// in every peer's UI (they enumerate from the state event) for up to the 4h expiry.
async fn withdraw_membership_best_effort(room: &matrix_sdk::Room) {
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        crate::rtc::leave_rtc_session(room),
    )
    .await;
}

/// One-shot diagnostic: dump peers' raw call-membership events so we can see the
/// EXACT format this deployment uses (legacy m.call.member vs new m.rtc.member) and
/// replicate it, so peers' membership manager recognizes our device.
async fn dump_memberships(room: &matrix_sdk::Room) {
    let mut opts = matrix_sdk::room::MessagesOptions::backward();
    opts.limit =
        matrix_sdk::ruma::UInt::new(120).unwrap_or_else(|| matrix_sdk::ruma::UInt::from(120u16));
    opts.filter.types = Some(vec![
        "m.call.member".to_owned(),
        "m.rtc.member".to_owned(),
        "org.matrix.msc3401.call.member".to_owned(),
    ]);
    match room.messages(opts).await {
        Ok(resp) => {
            let mut seen = std::collections::HashSet::new();
            let mut n = 0;
            for ev in &resp.chunk {
                if let Ok(v) = ev.raw().deserialize_as::<serde_json::Value>() {
                    let ty = v.get("type").and_then(|s| s.as_str()).unwrap_or("?").to_string();
                    let sk = v.get("state_key").and_then(|s| s.as_str()).unwrap_or("").to_string();
                    if seen.insert((ty.clone(), sk.clone())) {
                        n += 1;
                        eprintln!("[memdump] {}", serde_json::to_string(&v).unwrap_or_default());
                    }
                }
            }
            eprintln!("[memdump] {n} distinct membership events dumped");
        }
        Err(e) => eprintln!("[memdump] failed: {e}"),
    }
}

/// Log one non-key to-device event (`v` = the WHOLE event {type, sender, content}). Peers'
/// `io.element.call.encryption_keys` never install from here: the sync loop hands the
/// Olm-decrypted ones to crate::key_intake (the trust rules) and rejects the rest.
fn ingest_todevice_value(v: &serde_json::Value, src: &str) {
    let ty = v.get("type").and_then(|t| t.as_str()).unwrap_or("");
    if ty == crate::e2ee_keys::ENCRYPTION_KEYS_EVENT {
        // Media keys are taken ONLY through crate::key_intake (the trust rules); nothing here installs one.
        eprintln!(
            "[call] encryption_keys ({src}) from {} not taken outside the key intake",
            v.get("sender").and_then(|s| s.as_str()).unwrap_or("?")
        );
    } else if ty != "m.room.key" && ty != "m.room_key" && ty != "m.room.encrypted" {
        eprintln!("[td/{src}] {ty} from {}", v.get("sender").and_then(|s| s.as_str()).unwrap_or("?"));
    }
}

/// Process one to-device event straight from the sync response (more reliable than
/// a to-device `add_event_handler` under the manual `sync_once` loop): logs non-megolm
/// types so we can see exactly what to-device traffic peers send us (media keys go
/// through crate::key_intake instead).
pub fn ingest_todevice_raw(raw: &Raw<AnyToDeviceEvent>) {
    if let Ok(v) = raw.deserialize_as::<serde_json::Value>() {
        ingest_todevice_value(&v, "sync");
    }
}

/// Watch the call's E2EE key state while it lasts: every few seconds, escalate peers stuck in
/// MissingKey (>10 s = the user has a black/silent peer). Peers' keys arrive ONLY over
/// Olm-encrypted to-device through crate::key_intake: the room-event key intake (the retired
/// Element Call / pre-2026-09-21 natives' room mirror) is removed — room events carry no Olm
/// device binding and no call-membership check, and let any room member fill the peer-key
/// registry (the web removed it 2026-09-23; natives stopped writing them 2026-09-21).
async fn install_peer_keys_loop(room_id: String) {
    eprintln!("[recv0-keywatch] key watch started for {room_id} (to-device keys only)");
    let mut tick: u32 = 0;
    loop {
        if current_call().lock().await.is_none()
            || active_call_room().lock().unwrap().as_deref() != Some(room_id.as_str())
        {
            break; // call ended (or the active call moved to another room)
        }
        for (id, secs) in tinhat_streamer::call::stuck_missing_keys(10) {
            eprintln!(
                "[recv5-e2ee] WARN: {id} stuck in MissingKey ≥{secs}s — their media key is not reaching us; their tiles are black/silent for this user (peers re-announce on the ladder)"
            );
        }
        tick += 1;
        let secs = if tick < 30 { 2 } else { 4 };
        tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
    }
    eprintln!("[recv0-keywatch] key watch ended");
}

/// Headless verification (no GUI): dump the peer keys the ROOM transport currently
/// exposes for a room, so we can confirm they parse into a key under the live peer's
/// identity. Run via `TINHAT_DUMP_ROOMKEYS=<room_id>` (not in a release build).
pub async fn dump_room_keys(room_id: &str) {
    let Some(client) = crate::session::client() else {
        eprintln!("[dumpkeys] not signed in");
        return;
    };
    let Ok(rid) = matrix_sdk::ruma::RoomId::parse(room_id) else {
        eprintln!("[dumpkeys] bad room id");
        return;
    };
    let Some(room) = client.get_room(&rid) else {
        eprintln!("[dumpkeys] room not found in store");
        return;
    };
    match fetch_peer_keys(&room).await {
        Ok(keys) => {
            eprintln!("[dumpkeys] {} key entries from room transport:", keys.len());
            for (k, ts) in &keys {
                eprintln!("[dumpkeys]   identity={} index={} ts={ts}", k.identity, k.index);
            }
        }
        Err(e) => eprintln!("[dumpkeys] fetch failed: {e}"),
    }
}

/// Memories (0.8.7): join the room's call as the recorder and STAY until `stop` flips
/// (marker cleared / call emptied — the service watches that) or the SFU ends us.
/// Same plumbing as [`headless_join`]; the actual capture happens inside the streamer
/// via `set_record_dir` (per-track chains built on TrackSubscribed).
pub async fn vod_join_until(room_id: &str, stop: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    let my_gen = join_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    match do_join(room_id, false, my_gen, false).await {
        Ok(mut rx) => {
            eprintln!("[vod] joined {room_id} for recording");
            crate::bridge::runtime().spawn(install_peer_keys_loop(room_id.to_string()));
            // SFU-truth peer tracking: Matrix memberships can ghost for hours after an
            // unclean (or headless) exit, but ParticipantJoined/Left is what's REALLY
            // in the call. Self-leave once the call has been empty for EMPTY_GRACE —
            // counted from the last leave (or from join, if nobody ever shows up).
            const EMPTY_GRACE: std::time::Duration = std::time::Duration::from_secs(90);
            let mut live_peers: u32 = 0;
            let mut empty_since = tokio::time::Instant::now();
            loop {
                if stop.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                if live_peers == 0 && empty_since.elapsed() >= EMPTY_GRACE {
                    eprintln!("[vod] call empty for {}s — ending recording session", EMPTY_GRACE.as_secs());
                    break;
                }
                match tokio::time::timeout(std::time::Duration::from_millis(500), rx.recv()).await {
                    Ok(Some(CallEvent::ConnectionState { disconnected: true, .. })) => {
                        eprintln!("[vod] SFU disconnected — ending recording session");
                        break;
                    }
                    Ok(Some(CallEvent::ParticipantJoined { identity })) => {
                        live_peers += 1;
                        rotation_sfu_event(room_id, &identity, false);
                    }
                    Ok(Some(CallEvent::ParticipantLeft { identity })) => {
                        rotation_sfu_event(room_id, &identity, true);
                        live_peers = live_peers.saturating_sub(1);
                        if live_peers == 0 {
                            empty_since = tokio::time::Instant::now();
                            eprintln!("[vod] last participant left — leaving in {}s unless someone returns", EMPTY_GRACE.as_secs());
                        }
                    }
                    Ok(Some(_)) => {}
                    Ok(None) => break,
                    Err(_) => {} // 500ms tick
                }
            }
            if let Some(call) = current_call().lock().await.take() {
                call.close().await; // close() finalizes the capture chains
            }
            eprintln!("[vod] left {room_id}; recording finalized");
        }
        Err(e) => eprintln!("[vod] join failed for {room_id}: {e}"),
    }
}

/// Headless verification (no GUI/render): join the room's call, install peer keys
/// (room transport), and drain call events for `secs`, then leave. The `[recv4-lkid]`
/// / `[recv5-e2ee]` traces show whether a LIVE peer's media DECRYPTS (state=Ok) — i.e.
/// validates the decrypt path end-to-end without the QML render layer or a GUI click.
/// Run via `TINHAT_AUTOJOIN=<room_id>`.
pub async fn headless_join(room_id: &str, secs: u64) {
    let mut my_gen = join_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    let mut joined = do_join(room_id, false, my_gen, false).await;
    // M1 in the lab: the gates answer the "hosted elsewhere" sheet through TINHAT_TEST_CALL_HOST
    if let Err(prompt) = joined.as_ref().map(|_| ()).map_err(|e| e.strip_prefix(HOST_ASK).map(str::to_string)) {
        if let (Some(prompt), Some(client)) = (prompt, crate::session::client()) {
            if headless_host_answer(&client, room_id, &prompt).await {
                my_gen = join_gen().fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                joined = do_join(room_id, false, my_gen, false).await;
            } else {
                eprintln!("[call-host] cancelled — not joining");
            }
        }
    }
    let _ = my_gen;
    match joined {
        Ok(mut rx) => {
            eprintln!("[autojoin] joined {room_id}; draining events for {secs}s");
            crate::bridge::runtime().spawn(install_peer_keys_loop(room_id.to_string()));
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(secs);
            while tokio::time::Instant::now() < deadline {
                match tokio::time::timeout(std::time::Duration::from_millis(500), rx.recv()).await {
                    Ok(Some(CallEvent::VideoAdded { id, participant, .. })) => {
                        eprintln!("[autojoin] remote video tile {id} from {participant}")
                    }
                    Ok(Some(CallEvent::VideoRemoved { id })) => eprintln!("[autojoin] video gone {id}"),
                    Ok(Some(CallEvent::ParticipantJoined { identity })) => {
                        eprintln!("[autojoin] participant joined {identity}");
                        rotation_sfu_event(room_id, &identity, false);
                        crate::bridge::runtime().spawn(announce_key_to_peer(room_id.to_string(), identity));
                    }
                    Ok(Some(CallEvent::ParticipantLeft { identity })) => {
                        eprintln!("[autojoin] participant left {identity}");
                        rotation_sfu_event(room_id, &identity, true);
                    }
                    Ok(Some(CallEvent::ConnectionState { reconnecting, disconnected, .. })) => {
                        rotation_connected(room_id, !reconnecting && !disconnected);
                    }
                    Ok(Some(_)) => {} // mute etc. — not needed here
                    Ok(None) => break,
                    Err(_) => {} // 500ms tick — keep waiting
                }
            }
            if let Some(call) = current_call().lock().await.take() {
                call.close().await;
            }
            eprintln!("[autojoin] left call");
        }
        Err(e) => eprintln!("[autojoin] join failed: {e}"),
    }
}

/// DIAGNOSTIC ONLY (`TINHAT_DUMP_ROOMKEYS`; nothing installs these any more): read recent
/// `io.element.call.encryption_keys` room events (plaintext, or wrapped in
/// `m.room.encrypted` and decrypted by the SDK) and parse out the media keys they carry,
/// each paired with its event's `origin_server_ts` (the freshness stamp
/// `install_peer_key_at` compares — history re-reads must lose to fresher installs).
async fn fetch_peer_keys(
    room: &matrix_sdk::Room,
) -> Result<Vec<(crate::e2ee_keys::ReceivedKey, u64)>, String> {
    let mut opts = matrix_sdk::room::MessagesOptions::backward();
    opts.limit = matrix_sdk::ruma::UInt::new(100).unwrap_or_else(|| matrix_sdk::ruma::UInt::from(100u16));
    opts.filter.types = Some(vec![
        crate::e2ee_keys::ENCRYPTION_KEYS_EVENT.to_owned(),
        "m.room.encrypted".to_owned(),
    ]);
    let resp = room.messages(opts).await.map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for ev in &resp.chunk {
        let Ok(v) = ev.raw().deserialize_as::<serde_json::Value>() else {
            continue;
        };
        if v.get("type").and_then(|t| t.as_str()) != Some(crate::e2ee_keys::ENCRYPTION_KEYS_EVENT) {
            continue;
        }
        let sender = v.get("sender").and_then(|s| s.as_str()).unwrap_or("");
        let ts_ms = v.get("origin_server_ts").and_then(|t| t.as_u64()).unwrap_or(0);
        if let Some(content) = v.get("content") {
            out.extend(
                crate::e2ee_keys::parse_encryption_keys_any(sender, content)
                    .into_iter()
                    .map(|k| (k, ts_ms)),
            );
        }
    }
    Ok(out)
}

/// Raw uplink measurement — a plain HTTPS POST to the user's server's discard sink
/// (`<api>/speedtest/up`: it counts the bytes and answers `{bytes, ms}`, so the bytes
/// really do cross the wire and are really timed).
///
/// This exists because the LiveKit probe CANNOT measure a link on its own:
/// congestion control only raises its estimate while the sender is actually using
/// its allocation, so a machine that can't encode fast enough reports its own
/// encoder speed as though it were the connection (measured: 5.7 Mbps reported over a
/// path with 33 Gbps of headroom). Measuring the uplink without a codec in the way
/// is what lets us tell the user WHICH side is the limit.
///
/// Starts small and grows while each round is quick, so a slow line is not made to
/// push a huge body: worst case a few seconds, best case a good sample. Returns
/// None if the sink is unreachable — the caller then reports the media number alone
/// rather than inventing a cause.
async fn uplink_probe() -> Option<f64> {
    let base = crate::proxy::base();
    if base.is_empty() {
        eprintln!("[conntest] uplink probe skipped — not signed in to a server");
        return None;
    }
    let sink = format!("{base}/speedtest/up");
    // ONE fixed 8 MB round — deliberately not adaptive. 8 MB takes ~2s on a 30 Mbps
    // uplink (a good sample) and is trivially small for the server; growing the body
    // until the transfer felt "long enough" would have turned our own endpoint into a
    // traffic sink, so the size is capped and the server caps it again at 12 MB.
    const BYTES: usize = 8 * 1024 * 1024;
    let client = matrix_sdk::reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(25))
        .build()
        .ok()?;
    let t0 = std::time::Instant::now();
    let resp = client.post(&sink).body(vec![0x5Au8; BYTES]).send().await;
    let dt = t0.elapsed().as_secs_f64();
    match resp {
        Ok(r) if r.status().is_success() => {
            if dt <= 0.0 {
                return None;
            }
            let mbps = (BYTES as f64 * 8.0) / dt / 1.0e6;
            eprintln!("[conntest] uplink: {BYTES} bytes in {dt:.2}s = {mbps:.1} Mbps");
            Some(mbps)
        }
        // 429 = two other people are already testing. Back off rather than pile on;
        // the caller just reports the media number without naming a limiter.
        Ok(r) if r.status().as_u16() == 429 => {
            eprintln!("[conntest] uplink probe skipped — server busy (429)");
            None
        }
        Ok(r) => {
            eprintln!("[conntest] uplink sink returned HTTP {}", r.status());
            None
        }
        Err(e) => {
            eprintln!("[conntest] uplink probe failed: {e}");
            None
        }
    }
}

#[cfg(test)]
mod call_host_tests {
    use super::*;

    /// Calls round M1: a normal (non-lab) build never answers the call-host sheet from the environment — with the lab
    /// variables set, the sheet still asks and the headless path cancels.
    #[cfg(not(feature = "lab-call-host"))]
    #[test]
    fn a_normal_build_ignores_the_lab_answer() {
        std::env::set_var("TINHAT_TEST_CALL_HOST", "always");
        std::env::set_var("TINHAT_GUI_AUTOJOIN", "!lab:a.test");
        assert_eq!(lab_call_host_answer(), None);
        assert_eq!(gui_test_call_host_answer(), None);
        std::env::remove_var("TINHAT_TEST_CALL_HOST");
        std::env::remove_var("TINHAT_GUI_AUTOJOIN");
    }
}

#[cfg(test)]
mod recorder_tests {
    use super::*;

    #[test]
    fn the_recorder_is_whoever_the_server_announces() {
        let rec = Some("@recorder:maplehouse.tinhat.me");
        assert!(recorder_identity("@recorder:maplehouse.tinhat.me:DEV1", rec));
        assert!(recorder_identity("@recorder:maplehouse.tinhat.me", rec));
        assert!(!recorder_identity("@ana:maplehouse.tinhat.me:DEV1", rec));
        assert!(!recorder_identity("@recorder:other.test:DEV1", rec));
        assert!(!recorder_identity("recorder", rec));
        // no recorder announced: nobody is one
        assert!(!recorder_identity("@recorder:example.com:ABC", None));
    }
}

#[cfg(test)]
mod muted_camera_tests {
    use super::*;

    /// 12.1.3 (cryptor-not-ready): the SFU's blank frames are never played (they don't decrypt), so a MUTED remote
    /// camera must be drawn as the avatar, never frozen on its last frame; unmuting brings the video tile back.
    #[test]
    fn a_muted_camera_is_drawn_as_the_avatar() {
        let who = "@ana:mute.test:DEV1".to_string();
        let tiles = vec![("vid_TR_cam".to_string(), who.clone(), false), ("vid_TR_ss".to_string(), who.clone(), true)];
        let participants: std::collections::HashSet<String> = [who.clone()].into_iter().collect();
        let muted = std::collections::HashSet::new();
        // (kind, id, cameraMuted) of this person's tiles
        let rows = |b: &BuiltTiles| -> Vec<(String, String, bool)> {
            let v: Vec<serde_json::Value> = serde_json::from_str(&b.json).unwrap();
            v.iter()
                .filter(|t| t["participant"] == who.as_str())
                .map(|t| (t["kind"].as_str().unwrap().to_string(), t["id"].as_str().unwrap().to_string(), t["cameraMuted"] == true))
                .collect()
        };
        muted_cameras().lock().unwrap().remove(&who);
        let live = rows(&build_tiles(&tiles, &participants, &muted));
        assert!(live.contains(&("video".into(), "vid_TR_cam".into(), false)), "camera on: video tile, {live:?}");
        assert!(!live.iter().any(|r| r.0 == "avatar"), "camera on: no avatar tile, {live:?}");
        muted_cameras().lock().unwrap().insert(who.clone());
        let off = rows(&build_tiles(&tiles, &participants, &muted));
        // the SAME tile (same id: the delegate and its bound video surface live on), drawn as the avatar
        assert!(off.contains(&("video".into(), "vid_TR_cam".into(), true)), "camera muted: same tile, cameraMuted, {off:?}");
        assert!(!off.iter().any(|r| r.0 == "avatar"), "camera muted: no second (avatar) tile, {off:?}");
        assert!(off.contains(&("screenshare".into(), "vid_TR_ss".into(), false)), "a share is not a camera: {off:?}");
        muted_cameras().lock().unwrap().remove(&who);
        let back = rows(&build_tiles(&tiles, &participants, &muted));
        assert!(back.contains(&("video".into(), "vid_TR_cam".into(), false)), "unmuted: video again, {back:?}");
    }
}

#[cfg(test)]
mod superseded_membership_tests {
    use super::*;

    /// 12.1.3: a join may withdraw the membership it published unless a NEWER join's publish has landed in that room
    /// since (publishes and withdrawals take turns under the membership write lock).
    #[test]
    fn a_join_withdraws_only_what_no_newer_join_published() {
        // nobody published here yet / we were the last to publish: withdraw
        assert!(withdraw_allowed(5, None));
        assert!(withdraw_allowed(5, Some(5)));
        // an OLDER join's publish doesn't protect anything
        assert!(withdraw_allowed(5, Some(3)));
        // a newer join published in this room: leave it alone
        assert!(!withdraw_allowed(5, Some(7)));
    }
}

#[cfg(test)]
mod watch_publish_tests {
    //! assembly-042 review (launch-gate): a watching device captures and publishes nothing until Talk here. Each
    //! publish entry point refuses while capture is barred; the join sound is skipped. Wiring test (the entry points
    //! are Qt-bound or need a live call): every one of them checks the guard before it starts anything.
    /// launch-gate 2026-11-07 (review item 2): every join ends a running voice note first, also one that publishes no mic
    /// (server-muted): the release used to happen only inside the mic start.
    #[test]
    fn a_join_ends_a_running_voice_note_before_the_mic_decision() {
        let ctl = include_str!("call_ctl.rs");
        let dj = &ctl[ctl.find("async fn do_join(").unwrap()..];
        let dec = dj.find("let mic_result = match crate::moderation::read_muted_by").unwrap();
        let rel = dj[..dec].rfind("voicenote::release_for_call").expect("do_join releases the recorder before deciding about the mic");
        assert!(dec - rel < 500, "right before the decision");
    }
    fn body_of(src: &str, sig: &str) -> String {
        let at = src.find(sig).unwrap_or_else(|| panic!("{sig} not found"));
        src[at..].chars().take(2400).collect()
    }
    #[test]
    fn every_publish_entry_refuses_while_watching() {
        let ctl = include_str!("call_ctl.rs");
        for sig in ["pub fn share_screen_with_sound(", "pub fn share_screen_source_with_sound(", "pub fn start_share_sound(", "pub fn toggle_camera(", "pub fn start_music(", "pub fn start_music_source("] {
            let b = body_of(ctl, sig);
            let guard = b.find("watch_refuses()").unwrap_or_else(|| panic!("{sig}: no watch guard"));
            let spawn = b.find("runtime().spawn").unwrap_or(usize::MAX);
            assert!(guard < spawn, "{sig}: the guard must come before anything starts");
            assert!(b[guard..].contains("WATCH_HINT"), "{sig}: the refusal says tap Talk first");
        }
        let sb = include_str!("soundboard.rs");
        let g = sb.find("crate::call_ctl::watch_refuses()").expect("soundboard: no watch guard");
        assert!(g < sb.find("tinhat_streamer::play_url_in_call(&url)").unwrap(), "soundboard: guard before the publish");
        let js = include_str!("joinsound.rs");
        let g = js.find("crate::call_ctl::watching_now()").expect("joinsound: no watching check");
        assert!(g < js.find("tinhat_streamer::play_url_in_call(&play)").unwrap(), "joinsound: skipped before the publish");
        let b = body_of(ctl, "// Our join sound, published into the call we just joined");
        assert!(b.contains("if !WATCHING.load("), "the join path skips the join sound while watching");
        assert_eq!(super::WATCH_HINT, "You're watching — tap Talk first");
        // the backstop under them (a request queued or picked before Watch began): every streamer publish entry
        let st = include_str!("../../streamer/src/call.rs");
        for sig in ["async fn publish_aux(", "async fn publish_aux_pipewire(", "pub async fn publish_screenshare(", "pub async fn publish_camera("] {
            let b = body_of(st, sig);
            assert!(b.contains("if capture_barred() {"), "{sig}: no capture-bar backstop");
        }
    }
    /// A share that ended on its own: the words (shared with Tin Hat Web, testvectors/share-stopped) and the notice
    /// with its "Share again" button in AppCore.qml.
    #[test]
    fn a_share_that_stopped_on_its_own_says_so_with_a_share_again_button() {
        use crate::call_ctl::{SHARE_RESIZE_FAILED_STATUS, SHARE_RESIZE_GAVE_UP_STATUS, SHARE_SOURCE_GONE_STATUS};
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../testvectors/share-stopped/vectors.json")).unwrap();
        let w = |k: &str| v[k].as_str().unwrap().to_string();
        assert_eq!(SHARE_SOURCE_GONE_STATUS, w("gone"));
        assert_eq!(SHARE_RESIZE_FAILED_STATUS, v["desktopOnly"]["resizeFailed"].as_str().unwrap());
        assert_eq!(SHARE_RESIZE_GAVE_UP_STATUS, v["desktopOnly"]["resizeGaveUp"].as_str().unwrap());
        for s in [SHARE_SOURCE_GONE_STATUS, SHARE_RESIZE_FAILED_STATUS, SHARE_RESIZE_GAVE_UP_STATUS] {
            assert!(s.starts_with(&w("prefix")), "{s}");
        }
        let core = include_str!("../qml/AppCore.qml");
        let handler = &core[core.find("onMCallStatusChanged:").expect("the call status handler")..];
        let handler = &handler[..handler.find("onMStatusChanged:").expect("the next handler")];
        assert!(handler.contains(&format!("indexOf(\"{}\") === 0", w("prefix"))), "the notice is chosen by the prefix");
        assert!(handler.contains(&format!("core.notifyAction(mCallStatus, {}, \"{}\"", v["noticeMs"], w("action"))), "the button and how long it stays");
        assert!(handler.contains("openStreamPopover()"), "the button opens the share picker");
        let main = include_str!("../qml/Main.qml");
        assert!(main.contains("function openStreamPopover() { streamPopover.open() }"));
        // every platform ends a share whose capture died (Linux left it "live" on repeated frames until 12.1.15)
        let ctl = include_str!("call_ctl.rs");
        let hook = &ctl[ctl.find("call.set_share_dead_hook(hook);").expect("the hook")..];
        let before = &ctl[..ctl.len() - hook.len()];
        let block = &before[before.rfind("// Auto-end screen shares whose capture dies on its own").expect("the block")..];
        assert!(!block.contains("cfg!(windows)"), "the capture-died hook is installed on every platform");
        assert!(block.contains("if call.stop_screenshare_if(&sid).await {") && block.contains("SHARE_SOURCE_GONE_STATUS"), "only the share that died is stopped");
    }

    /// D02.2 (12.1.16): a share live when a call drops comes back with the automatic rejoin, on the same source
    /// (tinhat_streamer::share_carry, unit-tested there); the words are the shared vectors' (Tin Hat Web says
    /// `rejoined` with its Share again button, a browser needs the click).
    #[test]
    fn a_share_comes_back_with_the_auto_rejoin() {
        use crate::call_ctl::{SHARE_BACK_STATUS, SHARE_NOT_BACK_STATUS};
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../testvectors/share-stopped/vectors.json")).unwrap();
        assert_eq!(SHARE_NOT_BACK_STATUS, v["rejoined"].as_str().unwrap());
        assert!(SHARE_NOT_BACK_STATUS.starts_with(v["prefix"].as_str().unwrap()), "the failure gets the Share again notice");
        assert_eq!(SHARE_BACK_STATUS, v["desktopOnly"]["back"].as_str().unwrap());
        // the code only: these assertions' own strings must not satisfy them
        let all = include_str!("call_ctl.rs");
        let ctl = &all[..all.find("\n#[cfg(test)]").expect("the tests")];
        // armed at the drop, only for an auto-rejoin of a call that was sharing, BEFORE its teardown runs
        assert!(ctl.contains("let carry_share = auto_rejoin && (*o.sharing() || tinhat_streamer::share_orphan_waiting());"));
        let td = &ctl[ctl.find("if carry_share {\n").expect("the arm")..];
        assert!(td.find("tinhat_streamer::arm_share_carry(&rid, carry_epoch).await;").unwrap() < td.find("teardown_call_session(rid.clone(), Some(qt3.clone())).await;").unwrap());
        // the rejoined call of that room publishes it again
        let bj = &ctl[ctl.find("fn begin_join(").unwrap()..];
        let bj = &bj[..bj.find("\n    fn ").unwrap_or(bj.len())];
        assert!(bj.contains("tinhat_streamer::take_carried_share(&rid).await") && bj.contains("call.publish_screenshare(cast).await"));
        assert!(bj.contains("set_status(QString::from(SHARE_BACK_STATUS))") && bj.contains("set_status(QString::from(SHARE_NOT_BACK_STATUS))"));
        // no rejoin = nothing kept: Leave (both paths: leave_now) and a recovery that doesn't run
        assert!(ctl.matches("tinhat_streamer::drop_carried_share()").count() >= 1);
        assert!(ctl.matches("leave_now(); // 5-1").count() >= 2);
        // the streamer's close hands the cast to the carry instead of closing it
        let st = include_str!("../../streamer/src/call.rs");
        assert!(st.contains("if let Some(screencast) = crate::share_carry::share_closing(Some(screencast)) {"));
    }

    /// 5-1 (fix1216): mute and Leave never wait behind a share restart / resume holding the call's lock, and no capture
    /// starts in a call that was left. (The rules themselves: share_carry's epoch tests, capture_lease's end_session_now
    /// test, call.rs's mic_tx_frame test.)
    #[test]
    fn mute_and_leave_never_wait_for_the_call_and_a_left_call_starts_no_capture() {
        let all = include_str!("call_ctl.rs");
        let ctl = &all[..all.find("\n#[cfg(test)]").expect("the tests")];
        let body = |sig: &str| -> &str {
            let at = ctl.find(sig).unwrap_or_else(|| panic!("{sig}"));
            let b = &ctl[at..];
            &b[..b.find("\n    }\n").or_else(|| b.find("\n}\n")).unwrap()]
        };
        // the mute: the encoder's gate is set before the lock is taken
        let am = body("fn apply_mic(");
        let gate = am.find("tinhat_streamer::set_mic_tx_muted(muted);").expect("apply_mic sets the mic gate");
        assert!(gate < am.find("cell.lock().await").expect("then the publication mute"), "the gate comes first");
        assert!(gate < am.find("if !muted && *self.server_muted() {").unwrap(), "before the server-mute return (review r2)");
        // a join starts with the gate following its intent again (a Leave latched it closed)
        let bj0 = body("fn begin_join(");
        assert!(bj0.find("tinhat_streamer::mic_tx_new_call();").unwrap() < bj0.find("tinhat_streamer::set_mic_tx_muted(").unwrap());
        // a Leave: the mic gate, the call's leases and the share resume, all at once and without the call
        let ln = {
            let at = ctl.find("fn leave_now(").expect("leave_now");
            &ctl[at..at + ctl[at..].find("\n}\n").unwrap()]
        };
        for s in ["tinhat_streamer::mic_tx_leave();", "tinhat_streamer::capture_lease::end_session_now(\"leave\");", "tinhat_streamer::cancel_resume("] {
            assert!(ln.contains(s), "leave_now: {s}");
        }
        assert!(!ln.contains(".await"), "leave_now waits for nothing");
        let lc = body("pub fn leave_call(");
        assert!(lc.contains("leave_now(); // 5-1"), "Leave during a drop's teardown");
        let hu = body("fn hang_up(");
        assert!(hu.contains("leave_now(); // 5-1"), "Leave of a live call");
        // the gate mirrors every Qt-side write of the mic's intent (review r1: only the Qt thread writes it)
        let writes: Vec<usize> = ctl.match_indices(".as_mut().set_mic_muted(").map(|(i, _)| i).collect();
        assert!(writes.len() >= 5);
        for i in writes {
            let next = &ctl[i..(i + 700).min(ctl.len())];
            assert!(next.contains("tinhat_streamer::set_mic_tx_muted("), "a micMuted write without the gate: {}", &ctl[i..i + 60]);
        }
        // the resume checks the Leave AFTER it got the call (a Leave while it waited for the lock cancels it)
        let bj = &ctl[ctl.find("fn begin_join(").unwrap()..];
        let lock_at = bj.find("let mut guard = cell.lock().await;\n                            // 5-1").expect("the resume's lock");
        let check = bj[lock_at..].find("tinhat_streamer::resume_still_wanted(epoch)").expect("checked after the lock");
        let publish = bj[lock_at..].find("call.publish_screenshare(cast).await").unwrap();
        assert!(check < publish);
        // the arm belongs to the epoch read at the drop
        assert!(ctl.contains("let carry_epoch = tinhat_streamer::resume_epoch();"));
    }

    /// 5-6 (fix1216): a restart whose re-publish lost the call keeps its source for the rejoin, and a share live at the drop
    /// always ends in the share back or "Share again".
    #[test]
    fn a_restart_that_lost_the_call_still_brings_the_share_back_or_says_share_again() {
        let st = include_str!("../../streamer/src/call.rs");
        let at = st.find("pub async fn restart_screenshare(&mut self)").unwrap();
        let rs = &st[at..at + st[at..].find("\n    }\n").unwrap()];
        let lost = rs
            .find("if e.to_string() == crate::call_health::NOT_CONNECTED_ERR && lease.valid() {")
            .expect("the lost-call branch, only while the call is still ours");
        assert!(rs.contains("let carry_epoch = crate::share_carry::resume_epoch();"));
        assert!(rs[lost..].find("crate::share_carry::keep_after_lost(screencast, carry_epoch).await;").unwrap() < rs[lost..].find("screencast.close()").unwrap(), "kept, not closed");
        let all = include_str!("call_ctl.rs");
        let ctl = &all[..all.find("\n#[cfg(test)]").unwrap()];
        let bj = &ctl[ctl.find("fn begin_join(").unwrap()..];
        let lost_arm = bj.find("tinhat_streamer::Resume::Lost => {").expect("the Lost case");
        assert!(bj[lost_arm..lost_arm + 600].contains("set_status(QString::from(SHARE_NOT_BACK_STATUS))"), "Lost says Share again");
    }

    /// D02.7 (12.1.16): the others are told when someone's share ends (the web's viewerShareEnded, the same vectors).
    #[test]
    fn viewers_are_told_when_a_share_ends() {
        use crate::call_ctl::{viewer_share_ended_status, SHARE_VIEWER_ENDED, VIEWER_SHARE_GRACE};
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../testvectors/share-stopped/vectors.json")).unwrap();
        assert_eq!(SHARE_VIEWER_ENDED, v["viewerEnded"].as_str().unwrap());
        assert_eq!(VIEWER_SHARE_GRACE.as_millis() as u64, v["viewerGraceMs"].as_u64().unwrap());
        assert_eq!(viewer_share_ended_status("Ana", true, false, false).as_deref(), Some("Ana stopped sharing their screen"));
        assert_eq!(viewer_share_ended_status("Ana", false, false, false), None, "a leave has its own cue");
        assert_eq!(viewer_share_ended_status("rec", true, true, false), None);
        assert_eq!(viewer_share_ended_status("Ana", true, false, true), None, "a re-published share (quality change) didn't end");
        assert!(!viewer_share_ended_status("Ana", true, false, false).unwrap().starts_with(v["prefix"].as_str().unwrap()), "no Share again for viewers");
        let ctl = include_str!("call_ctl.rs");
        let at = ctl.find("CallEvent::VideoRemoved { id } => {").unwrap();
        let body = &ctl[at..at + 2800];
        assert!(body.contains("if let Some((_, who, true)) = tiles.iter().find(|(t, _, _)| t == &id).cloned() {"), "only a share tile");
        assert!(body.contains("tokio::time::sleep(VIEWER_SHARE_GRACE).await;") && body.contains("tinhat_streamer::participant_present(&who)"));
        assert!(body.contains("let _ = qt_v.queue(move |mut o| {\n                                            if join_gen_stale(my_gen) {"), "checked where the status is set");
        assert!(body.contains("viewer_share_ended_status(&name, present, is_vod_bot(&who), again)"));
    }

    #[test]
    fn a_join_press_is_always_a_normal_join() {
        // every user-facing Join goes through join_call_pressed (clears a stale watch intent); internal rejoins don't
        for (f, src) in [
            ("HeaderIsland.qml", include_str!("../qml/HeaderIsland.qml")),
            ("CallIsland.qml", include_str!("../qml/CallIsland.qml")),
            ("ActionsHost.qml", include_str!("../qml/ActionsHost.qml")),
            ("PadBar.qml", include_str!("../qml/PadBar.qml")),
            ("Main.qml", include_str!("../qml/Main.qml")),
        ] {
            assert!(!src.contains("callctl.joinCall("), "{f}: a Join press must call joinCallPressed");
        }
        // 12.1.7: every join of the controller goes through the watch ledger (watch_session.rs; the state table's rows
        // are its own tests): a press starts an episode, internal rejoins ask the ledger, nothing else chooses a mode
        let ctl = include_str!("call_ctl.rs");
        let code = &ctl[..ctl.find("#[cfg(test)]").unwrap()];
        assert!(!code.contains("watch_intent"), "the room-keyed watch intent is gone");
        let calls: Vec<_> = code.match_indices(".join_call(").collect();
        assert_eq!(calls.len(), 0, "nothing inside the controller calls join_call (a press): internal joins ask the ledger");
        let jc = body_of(ctl, "pub fn join_call(self");
        assert!(jc[..300].contains("self.join_call_pressed(room_id)"), "join_call is a press");
        assert!(body_of(ctl, "pub fn join_call_pressed(").contains("watch_ledger().press_join("));
        assert!(body_of(ctl, "pub fn switch_call(").contains("watch_ledger().press_switch("));
        assert!(body_of(ctl, "pub fn watch_call(").contains("watch_ledger().press_watch("));
        // Leave ends the episode BEFORE the "a teardown is already running" early return (the round-3 escape)
        let lv = body_of(ctl, "pub fn leave_call(");
        assert!(lv.find("watch_ledger().press_leave()").unwrap() < lv.find("if *self.hanging_up() {").unwrap());
        assert!(lv.contains("*call_started().lock().unwrap() = None;"), "Leave during a teardown cancels the auto-rejoin");
        // the join's mode comes from the ledger before anything is set or spawned; the bar follows it
        let bj: String = ctl[ctl.find("fn begin_join(").unwrap()..].chars().take(9000).collect();
        let sj = bj.find("watch_ledger().start_join(id)").expect("begin_join asks the ledger");
        assert!(sj < bj.find("set_connecting(true)").unwrap() && sj < bj.find("set_capture_barred(watch)").unwrap());
        // the bar opens only on a normal join's start (above) or Talk here — never on a leave
        // (Talk here no longer opens it: WATCH-LEASE §1.6, it is Leave + a Join press of the same call)
        assert_eq!(code.matches("set_capture_barred(false)").count(), 0, "only a normal join's start and settle open the bar");
        assert!(body_of(ctl, "fn settle_watch_bar(").contains("set_capture_barred(l.bar)"));
        assert!(body_of(ctl, "fn teardown_finished(").contains("settle_watch_bar();"));
        let wt = body_of(ctl, "pub fn watch_talk(");
        assert!(wt.find("self.as_mut().leave_call();").unwrap() < wt.find("self.as_mut().join_call_pressed(").unwrap());
        assert!(!wt.contains("watch_ledger().talk(") && !wt.contains("publish_mic_muted") && !wt.contains("set_no_capture(false)"));
        // Pad Watch redesign (layer 1): a watch join takes the server's Watch token; watching sends no media key
        let dj: String = ctl[ctl.find("async fn do_join(").unwrap()..].chars().take(12000).collect();
        assert!(dj.contains("crate::livekit::request_watch_config(&client, &focus.service_url, &focus.alias)"));
        assert!(dj.find("if watch && decision.decision != \"own\"").unwrap() < dj.find("request_watch_config").unwrap());
        assert!(bj.contains("set_keys_receive_only(watch);") && bj.contains("do_join(&room_id, start_muted, my_gen, watch)"));
        let wc = body_of(ctl, "pub fn watch_call(");
        assert!(wc.find("pad_watch_offered()").unwrap() < wc.find("watch_ledger().press_watch(").unwrap());
        assert!(wc.contains("set_keys_receive_only(true)"));
        let ak = body_of(ctl, "pub(crate) async fn announce_key_to_members(");
        assert!(ak.find("if keys_receive_only() {").unwrap() < ak.find("key_recipients_now").unwrap(), "the one announce entry refuses while watching");
        // and the send boundary (Astra r3 #3): every batch's check and its send
        let ak_full: String = ctl[ctl.find("pub(crate) async fn announce_key_to_members(").unwrap()..].chars().take(9000).collect();
        assert!(ak_full.contains("|| keys_receive_only() {") && ak_full.contains("if keys_receive_only() {\n                    return false;"));
        let send_sites = code.matches("send_our_key_to_device(").count();
        assert_eq!(send_sites, 1, "our key leaves only through announce_key_to_members");
        assert_eq!(code.matches("request_watch_config(").count(), 1, "nothing but the join asks for a Watch token");
        // Layer 2: the Watch press closes the streamer bar and revokes every lease before the decision runs; sign-out
        // revokes; a watch join waits for every lease to end
        let wc2 = body_of(ctl, "pub fn watch_call(");
        assert!(wc2.find("tinhat_streamer::capture_lease::revoke(\"watch\")").unwrap() < wc2.find("self.as_mut().run_watch_decision(d, \"watch\")").unwrap());
        assert!(wc2.find("tinhat_streamer::set_capture_barred(true)").unwrap() < wc2.find("run_watch_decision").unwrap());
        assert!(body_of(ctl, "pub async fn leave_for_sign_out(").contains("capture_lease::revoke(\"signed out\")"));
        assert!(bj.find("capture_lease::pending() > 0").unwrap() < bj.find("watch_ledger().start_join(id)").unwrap());
        // every capture start of the streamer runs under a lease (leased_play), every store commits it
        let st2 = include_str!("../../streamer/src/call.rs");
        let st_code = st2; // (call.rs has #[cfg(test)] items early in the file: the whole source is checked)
        for what in ["\"mic capture start\"", "\"mic meter start\"", "\"share-audio capture start\"", "\"screen capture start\"", "\"camera capture start\""] {
            assert!(st_code.matches(what).count() >= 1, "{what}");
            for (i, _) in st_code.match_indices(what) {
                let mut a = i.saturating_sub(80);
                while !st_code.is_char_boundary(a) {
                    a -= 1;
                }
                let pre = &st_code[a..i];
                assert!(pre.contains("leased_play("), "{what} not started under a lease: …{pre}");
            }
        }
        assert!(st_code.contains("lease.commit_with(|| store_aux(slot"), "the aux store is the commit");
        assert!(st_code.contains("crate::capture_lease::end_session(self.keyring_gen);"), "close() ends the session's leases first");
        let rs = &st_code[st_code.find("pub async fn restart_screenshare(").unwrap()..];
        let rs = &rs[..rs.find("pub async fn publish_camera(").unwrap()];
        // (12.1.13: the re-publish goes through the bounded publish)
        assert!(rs.find("lease.filter(|l| l.valid())").unwrap() < rs.find(".publish_bounded(").unwrap(), "checked before re-publishing");
        assert!(rs.contains("if !lease.commit() {"));
        let lk = include_str!("../../streamer/src/lk_publish.rs");
        let cp = &lk[lk.find("pub async fn connection_probe(").unwrap()..];
        assert!(cp.find("Kind::ConnTest").unwrap() < cp.find("Room::connect(").unwrap() && cp.contains("leased_play(&lease, &pipeline"));
        assert!(!body_of(ctl, "fn hang_up(").contains("set_capture_barred"));
        // the recovery presents its episode's ticket; sign-out ends the episode; the queued join is the ledger's
        assert!(code.contains("watch_ledger().dropped(&room_id, auto_rejoin)") && code.contains("Some(watch_ledger().recover(ticket))"));
        assert!(body_of(ctl, "pub async fn leave_for_sign_out(").contains("watch_ledger().session_lost()"));
        assert!(body_of(ctl, "fn teardown_finished(").contains("watch_ledger().teardown_done()"));
        assert_eq!(code.matches("watch_ledger().resume(&room)").count(), 2, "both call-host go-aheads resume the episode");
        // the mic meter (Astra r1): refused while watching, at the app and in the streamer (under its lock), and the
        // streamer's meter bar follows the ledger after every decision
        assert!(body_of(ctl, "pub fn start_mic_monitor(").contains("if watch_ledger().watching() || tinhat_streamer::capture_barred() {"));
        let st = include_str!("../../streamer/src/call.rs");
        let mm: String = st[st.find("pub fn start_mic_monitor(").unwrap()..].chars().take(6000).collect();
        assert!(mm.find("if capture_barred() {").unwrap() < mm.find("audio_src_fragment(").unwrap());
        // Layer 2: started under its lease (held, PLAYING, re-checked) and committed only while the bar is open
        assert!(mm.contains("leased_play(&lease, &pipeline, 6000, \"mic meter start\")"), "started under the lease");
        assert!(mm.contains("if capture_barred() || !lease.commit() {"), "re-checked once PLAYING, and committed");
        assert!(body_of(st, "pub fn retire_mic_monitor_if_barred(").contains("cell.take()"));
        // r2: aux work is bound to its call; no AEC (mic) at a watch connect; the output meter never falls back to a bare source
        for f in ["async fn publish_aux(", "async fn publish_aux_pipewire("] {
            let b: String = st[st.find(f).unwrap()..].chars().take(5000).collect();
            assert!(b.contains("let origin = aux_participant()") && b.matches("!= origin").count() >= 2, "{f}");
        }
        assert!(st.contains("if !capture_barred() {\n            let _ = aec_start();"));
        assert!(!body_of(st, "pub fn start_output_monitor(").contains("None => audio_src_fragment(None)"));
        assert!(body_of(ctl, "pub fn run_connection_test(").contains("watch_ledger().watching() || tinhat_streamer::capture_barred()"));
        let smc: String = st[st.find("fn start_mic_capture(").unwrap()..].chars().take(1800).collect();
        assert!(smc.find("if capture_barred() {").unwrap() < smc.find("build_mic_pipeline()").unwrap(), "every call mic capture checks the bar");
        // a panic in a join / teardown task can't wedge connecting / the hangingUp gate (r3 #4)
        assert!(bj.contains("let _unwind = JoinUnwind {"));
        assert!(body_of(ctl, "async fn teardown_call_session(").contains("TeardownUnwind {"));
        assert!(body_of(ctl, "fn hang_up(").contains("TeardownUnwind {") || ctl[ctl.find("fn hang_up(").unwrap()..].contains("let mut unwind = TeardownUnwind {"));
    }
    #[test]
    fn watch_is_on_in_12_1_9_and_still_guarded() {
        // Pad on the phone, Step A (12.1.9): Watch is on; the op still checks the switch before anything else, and the
        // Pad window shows its strip only where the server offers Watch
        assert!(super::WATCH_AVAILABLE);
        let ctl = include_str!("call_ctl.rs");
        let b = body_of(ctl, "pub fn watch_call(");
        let off = b.find("if !WATCH_AVAILABLE {").expect("watch_call checks WATCH_AVAILABLE");
        assert!(off < b.find("press_watch(").unwrap() && b[off..].contains("WATCH_OFF_NOTE"));
        let pw = include_str!("../qml/PadWindow.qml");
        assert!(pw.contains("readonly property bool watchAvailable: true") && pw.contains("visible: watchAvailable && pad.padWatchOk && !pad.watchingHere"));
    }
    #[test]
    fn watch_refuses_follows_the_capture_bar() {
        tinhat_streamer::set_capture_barred(true);
        assert!(super::watch_refuses());
        tinhat_streamer::set_capture_barred(false);
        assert!(!super::watch_refuses());
    }
}

#[cfg(test)]
mod unmute_toast_rev_tests {
    //! 12.1.17 Stage B (the review's #2): an old Undo / ask toast must never lift a NEWER mute. Wiring test (the toast
    //! paths are Qt-bound and need a live call); the rules themselves are unmuteask.rs's toast_* vector tests, the
    //! revisions the streamer's server_mute_revisions_follow_the_packets. Mirrors the web's unmuterev.test.ts.
    fn body_of(src: &str, sig: &str, n: usize) -> String {
        let at = src.find(sig).unwrap_or_else(|| panic!("{sig} not found"));
        src[at..].chars().take(n).collect()
    }
    /// call_ctl.rs without this test module (its own search strings must never count as code).
    fn prod() -> &'static str {
        let all = include_str!("call_ctl.rs");
        &all[..all.find(concat!("mod unmute_toast", "_rev_tests {")).expect("the test module")]
    }
    #[test]
    fn unmute_toasts_check_the_mute_revision() {
        let ctl = prod();
        // both toasts pass the revisions they KEEP (never read fresh at the press: they'd always match)
        let calls: Vec<usize> = ctl.match_indices("queue_unmute_toast(&qt, gen, ").map(|(i, _)| i).collect();
        assert_eq!(calls.len(), 2, "the Undo toast and the ask toast");
        for at in calls {
            let call: String = ctl[at..].chars().take(200).collect();
            let call = &call[..call.find(';').unwrap()];
            assert!(call.ends_with(", &kept)"), "{call}: passes the revisions it keeps");
        }
        // the Undo: each revision as the streamer recorded my mute (publish_moderation_packet returns it)
        let m = body_of(ctl, "async fn moderate_async(", 4000);
        assert!(m.contains("if let Some((rev, replaced)) = tinhat_streamer::publish_moderation_packet(action, id, &my_name).await {"));
        assert!(m.contains("kept.push((id.clone(), rev));"));
        let st = include_str!("../../streamer/src/call.rs");
        let pm = body_of(st, "pub async fn publish_moderation_packet(", 2000);
        assert!(pm.contains("let (rev, replaced) = m.set_muted(target, &by, by_name);") && pm.contains("(rev, replaced, m.revs_now())"));
        assert!(pm.contains("Some((rev, replaced))"));
        // round 2: a late answer that overwrote a newer mute offers no Undo
        let w = m.find("let since = tinhat_streamer::mute_seq_now();").expect("the watermark");
        assert!(w < m.find("call_action_scoped(&room_id, action, &target, person).await").unwrap(), "taken before the request");
        assert!(m.contains("offered &= crate::unmuteask::undo_offered(replaced, since);"));
        assert!(m.contains("None if action == \"mute\" && offered => {"));
        // the ask: the revisions as the streamer RECEIVED it (a snapshot in the event), or a held ask's mute event's own
        assert!(st.contains("let _ = tx.send(CallEvent::UnmuteAsk { identity: who, revs: mute_revs_snapshot() });"));
        let ev = body_of(ctl, "CallEvent::UnmuteAsk { identity, revs } =>", 1200);
        assert!(ev.contains("match ask_kept(&identity, &revs, &unmute_scope(&identity)) {"));
        assert!(ev.contains("Some(kept) => decide_unmute_ask(&qt2, &room_id, identity, chime_gen, kept),"));
        assert!(!ev.contains("server_mute_info("), "round 3: never the live map");
        let d = body_of(ctl, "fn decide_unmute_ask(", 700);
        assert!(!d.contains("mute_revs_of(") && d.contains("on_unmute_ask(qt.clone(), room_id.to_string(), identity, gen, kept)"), "no fresh read at decision time");
        let r = body_of(ctl, "fn release_held_unmute_ask(", 900);
        assert!(r.contains("if let Some(kept) = ask_kept(identity, revs, &unmute_scope(identity)) {"), "a held ask keeps its mute event's revisions");
        assert!(!r.contains("mute_revs_of("), "round 3: never the live map");
        let st_code = &st[..st.find("\nmod tests {").unwrap()];
        let hp = body_of(st_code, "fn handle_moderation_packet(", 2400);
        assert!(hp.contains("m.set_muted(&pkt.target, &by, &name);") && hp.contains("m.revs_now()"), "the event's revisions are read under the recording lock");
        assert!(body_of(ctl, "fn queue_unmute_toast(", 1200).contains("\"revs\": revs"), "the toast carries them to QML");
        // the press: the call AND the revisions (and who it would reach now), before anything is unmuted
        let press = body_of(ctl, "pub fn unmute_from_toast(self: Pin<&mut Self>", 900);
        let v = press.find("toast_verdict_now(live, &revs.to_string(), &unmute_scope(&target))").expect("the press checks the revisions");
        let act = press.find("self.moderate_guarded(\"unmute\", &target, Some(revs.to_string()))").expect("the press unmutes, guarded");
        assert!(v < act && press[v..act].contains("if verdict != \"act\""), "a stale press stops before the unmute");
        // round 2: and again right before the request goes out, nothing awaited in between
        let m = body_of(ctl, "async fn moderate_async(", 4000);
        let g = m.find("if let Some(kept) = guard.as_deref() {").expect("the guard");
        let send = m.find("call_action_scoped(&room_id, action, &target, person).await").unwrap();
        assert!(g < send && !m[g..send].contains(".await"), "re-checked right before the send");
        assert!(m[g..send].contains("toast_verdict_now(gen != NO_CALL && asks_gen() == gen, kept, &unmute_scope(&target))"));
        assert!(body_of(ctl, "fn toast_verdict_now(", 300).contains("toast_verdict_with(same_call, revs, scope, tinhat_streamer::server_mute_rev)"));
        // QML hands the toast's own revisions back
        let qml = include_str!("../qml/AppCore.qml");
        assert!(qml.contains("callctl.unmuteFromToast(target, gen, revs)"));
        assert!(qml.contains("String(t.revs || \"[]\")"));
        // the streamer changes its mute map only together with the revisions
        let st = include_str!("../../streamer/src/call.rs");
        let code = &st[..st.find("\nmod tests {").expect("the streamer's tests module")];
        for (pat, want) in [(".muted.insert(", 1), (".muted.remove(", 1), (".muted.entry(", 0)] {
            let n = code.matches(pat).count();
            assert_eq!(n, want, "{pat}: the mute map changes only inside set_muted / clear_muted ({n} found)");
        }
        let helpers = body_of(code, "fn set_muted(&mut self", 1200);
        assert!(helpers.find(".muted.insert(").is_some() && helpers.find(".muted.remove(").is_some());
    }

    /// The press itself: the revisions the toast kept against the ones now (a fresh lookup at the press would always
    /// match, so the kept ones are the toast's own JSON).
    #[test]
    fn the_press_compares_the_kept_revisions_with_now() {
        let v = |same: bool, kept: &str, scope: &[&str], now: &dyn Fn(&str) -> Option<u64>| {
            let scope: Vec<String> = scope.iter().map(|x| x.to_string()).collect();
            super::toast_verdict_with(same, kept, &scope, now)
        };
        let kept = r#"[["@b:s:B",5],["@b:s:P",6]]"#;
        let person = ["@b:s:B", "@b:s:P"];
        assert_eq!(v(true, kept, &person, &|id| if id == "@b:s:B" { Some(5) } else { None }), "act");
        assert_eq!(v(true, kept, &person, &|id| if id == "@b:s:B" { Some(9) } else { Some(6) }), "stale:rev", "the review's case");
        assert_eq!(v(true, kept, &person, &|_| None), "stale:not-muted");
        assert_eq!(v(false, kept, &person, &|_| Some(5)), "stale:call");
        assert_eq!(v(true, "not json", &["@b:s:B"], &|_| Some(5)), "stale:rev", "nothing kept + reaching a muted device");
        assert_eq!(v(true, "[]", &[], &|_| Some(5)), "stale:not-muted");
        // a device the toast never kept, muted now (joined or muted since), is never reached by an old press
        let one = r#"[["@b:s:B",5]]"#;
        assert_eq!(v(true, one, &["@b:s:B", "@b:s:NEW"], &|id| if id == "@b:s:B" { Some(5) } else { Some(12) }), "stale:rev");
        assert_eq!(v(true, one, &["@b:s:B", "@b:s:NEW"], &|id| if id == "@b:s:B" { Some(5) } else { None }), "act");
        // what queue_unmute_toast writes is what the press reads
        let made = serde_json::to_string(&vec![("@b:s:B".to_string(), 5u64)]).unwrap();
        assert_eq!(v(true, &made, &["@b:s:B"], &|_| Some(5)), "act");
        assert_eq!(v(true, &made, &["@b:s:B"], &|_| Some(7)), "stale:rev");
    }

    /// Round 2: the press scope is the one the unmute reaches (moderate_async's person rule), and the ask keeps the
    /// revisions of its snapshot.
    #[test]
    fn the_press_scope_and_the_ask_snapshot() {
        let present: Vec<String> = ["@b:s:B", "@b:s:PAD", "@c:s:C"].iter().map(|x| x.to_string()).collect();
        let person_of = |id: &str| id.rsplit_once(':').map(|(p, _)| p.to_string()).unwrap_or_default();
        assert_eq!(super::unmute_scope_in("@b:s:B", &present, person_of), vec!["@b:s:B".to_string(), "@b:s:PAD".to_string()]);
        assert_eq!(super::unmute_scope_in("@c:s:C", &present, person_of), vec!["@c:s:C".to_string()]);
        assert_eq!(super::unmute_scope_in("@gone:s:G", &present, person_of), vec!["@gone:s:G".to_string()], "not present: itself");
        // A muted B (kept 5); B's Pad muted by someone since (9): the person-wide press must not lift it
        let scope = super::unmute_scope_in("@b:s:B", &present, person_of);
        let now = |id: &str| match id { "@b:s:B" => Some(5), "@b:s:PAD" => Some(9), _ => None };
        assert_eq!(super::toast_verdict_with(true, r#"[["@b:s:B",5]]"#, &scope, now), "stale:rev");
        assert_eq!(super::toast_verdict_with(true, r#"[["@b:s:B",5]]"#, &["@b:s:B".to_string()], now), "act", "control: one device");
        // the ask keeps the snapshot's revisions of its scope, nothing else
        let snap = vec![("@b:s:B".to_string(), 3), ("@c:s:C".to_string(), 4)];
        assert_eq!(super::kept_in(&snap, &scope), vec![("@b:s:B".to_string(), 3)]);
    }

    /// Round 3: an ask / a held ask's release goes by the revisions of ITS moment, never the live map. The two queued
    /// orderings: (a) asked while muted at 5, an unmute + a newer mute (9) land before the app reads the ask: it is
    /// decided with 5, so its press is stale against 9; (b) asked before the mute was recorded, the mute lands before
    /// the app reads it: held (not decided with nothing), then released by the mute event's own revisions; a sibling
    /// device muted after that event is never kept.
    #[test]
    fn asks_go_by_their_own_moment() {
        let b = "@b:s:B".to_string();
        let pad = "@b:s:PAD".to_string();
        let scope = vec![b.clone(), pad.clone()];
        // (a)
        let at_receipt = vec![(b.clone(), 5)];
        let kept = super::ask_kept(&b, &at_receipt, &scope).expect("muted as received: decided");
        assert_eq!(kept, vec![(b.clone(), 5)]);
        let made = serde_json::to_string(&kept).unwrap();
        assert_eq!(super::toast_verdict_with(true, &made, &scope, |id| (id == b).then_some(9)), "stale:rev");
        // (b)
        assert_eq!(super::ask_kept(&b, &[], &scope), None, "not muted as received: held");
        let mute_event = vec![(b.clone(), 5)];
        let kept = super::ask_kept(&b, &mute_event, &scope).expect("released by its mute event");
        let made = serde_json::to_string(&kept).unwrap();
        // the Pad is muted by someone (6) after that event: never kept, so the person-wide press stops
        let now = |id: &str| if id == b { Some(5) } else if id == pad { Some(6) } else { None };
        assert_eq!(super::toast_verdict_with(true, &made, &scope, now), "stale:rev");
        // control: nothing newer, the press acts
        assert_eq!(super::toast_verdict_with(true, &made, &scope, |id| (id == b).then_some(5)), "act");
    }

    /// Stage B (#3): an ask that beats the mute's announcement is held (bounded), then decided when the mute arrives.
    #[test]
    fn an_ask_before_the_mute_announcement_is_held_then_decided() {
        let ctl = prod();
        let ev = body_of(ctl, "CallEvent::UnmuteAsk { identity, revs } =>", 1200);
        let none = ev.find("None => {").expect("not muted as received: held");
        let hold = ev.find("hold_unmute_ask(&identity, chime_gen)").expect("held, not dropped");
        assert!(none < hold && ev[none..hold].contains("identity != my_identity && participants.contains(&identity)"));
        assert!(ev.contains("decide_unmute_ask(&qt2, &room_id, identity, chime_gen, kept)"));
        let h = body_of(ctl, "fn hold_unmute_ask(", 300);
        assert!(h.contains("crate::unmuteask::hold_put(&mut u.held, identity, wall_ms(), 64)"), "bounded (unmuteask's held scenarios)");
        let r = body_of(ctl, "fn release_held_unmute_ask(", 700);
        assert!(r.contains("crate::unmuteask::hold_take(&mut u.held, identity, wall_ms())"));
        assert!(r.contains("decide_unmute_ask(qt, room_id, identity.to_string(), gen, kept)"));
        // released when a mute arrives (packets and my own mute both raise ServerMuteChanged), dropped on leave
        let smc = body_of(ctl, "CallEvent::ServerMuteChanged { identity, muted: m, by, by_name, revs } =>", 1100);
        assert!(smc.contains("if m {") && smc.contains("release_held_unmute_ask(&qt2, &room_id, &identity, chime_gen, &revs)"));
        assert!(ctl.contains("u.held.remove(&identity); // (Stage B #3: and no held ask)"));
    }
}

/// 12.2.2 (share-dmabuf): a share that wanted the zero-copy capture and runs without it says so on its status line.
#[cfg(test)]
mod share_capture_status_tests {
    #[test]
    fn a_share_without_its_zero_copy_capture_says_so() {
        assert_eq!(super::sharing_status_for(None), "Sharing screen");
        let s = super::sharing_status_for(Some(tinhat_streamer::call::SHARE_CAPTURE_FALLBACK_TEXT));
        assert!(s.starts_with("Sharing screen (") && s.contains("zero-copy capture did not start"), "{s}");
        // AppCore.qml shows a status starting with "Your share stopped" as a notice with a Share again button: this
        // is a running share, so it must never look like one
        assert!(!s.starts_with("Your share stopped"));
    }
}

/// 12.3.1 (testvectors/share-sound): the controller's half of "the share's sound ends with the share". Source checks on
/// the code (sliced from before the first test module, so these needles can't satisfy themselves).
#[cfg(test)]
mod share_sound_tests {
    fn code() -> &'static str {
        let all = include_str!("call_ctl.rs");
        &all[..all.find("\n#[cfg(test)]").expect("the tests")]
    }
    fn body(sig: &str) -> &'static str {
        let c = code();
        let at = c.find(sig).unwrap_or_else(|| panic!("{sig} not found"));
        let rest = &c[at..];
        &rest[..rest.find("\n    }\n").unwrap_or_else(|| panic!("end of {sig}"))]
    }

    /// The share picker's sound starts only once the video is published, with the call still locked, and a failed
    /// start leaves no owned sound (vectors: "share fails to start", "portal cancelled").
    #[test]
    fn the_pickers_sound_starts_after_the_video_in_one_locked_step() {
        for sig in ["pub fn share_screen_with_sound(", "pub fn share_screen_source_with_sound("] {
            let b = body(sig);
            let lock = b.find("cell.lock().await").unwrap_or_else(|| panic!("{sig}: the call lock"));
            let publish = b.find("call.publish_screenshare(screencast)").unwrap_or_else(|| panic!("{sig}: the publish"));
            let sound = b.find("let sound = start_owned_share_sound(&audio, since, starting).await;").unwrap_or_else(|| panic!("{sig}: the sound"));
            let shown = b.find("o.as_mut().after_share_sound_start(sound)").unwrap_or_else(|| panic!("{sig}: the UI"));
            let sharing = b.find("o.as_mut().set_sharing(true);").unwrap_or_else(|| panic!("{sig}: sharing shown"));
            assert!(lock < publish && publish < sharing && sharing < sound && sound < shown, "{sig}: lock → video → sharing shown → sound → its UI");
            // coordinator 12-17: a Leave is never held up by a sound start: the call is let go before it; the stops are
            // read at the press (before the spawn), so a stop of this share from then on voids its sound
            let let_go = sharing + b[sharing..].find("drop(guard);").unwrap_or_else(|| panic!("{sig}: the call is let go before the sound"));
            assert!(sharing < let_go && let_go < sound, "{sig}: let go after the video, before the sound");
            assert!(b.find("let since = tinhat_streamer::music_stops_now();").unwrap() < b.find("crate::bridge::runtime().spawn(").unwrap(), "{sig}: stops read at the press");
            assert!(!b.contains("start_music_source"), "{sig}: no sound started any other way");
            let result_at = b.find("Ok::<(), String>(())\n").expect("the result");
            // (release review 6b) moved from: "share_start_failed_sound(&result).await;"
            let failed = b.find("share_start_failed_sound(&result, since, &pending).await;").unwrap_or_else(|| panic!("{sig}: share fails to start: the start-failure branch must end any owned sound"));
            assert!(failed > result_at, "{sig}: on the result of the whole start (portal, capture, publish)");
        }
        let f = body("async fn share_start_failed_sound<T>(result: &Result<T, String>, pressed: tinhat_streamer::MusicSince, attempt: &PendingShareGuard) {");
        // (release review 6b) its own call and attempt only, checked before anything is ended
        let scope = f.find("if pressed.session().is_none() || pressed.session() != tinhat_streamer::music_stops_now().session() || pending_share_others(attempt) {").expect("scoped to its call and attempt");
        assert!(scope < f.find("let guard = cell.lock().await;").unwrap(), "scoped first");
        assert!(body("fn pending_share_others(g: &PendingShareGuard) -> bool {").contains("p.as_ref().is_some_and(|x| x.gen != g.0 || x.presses > 1)"), "another press of this call on its way");
        assert!(f.contains("let live = guard.as_ref().is_some_and(|c| c.is_sharing());") && f.contains("if !live && tinhat_streamer::teardown_owned_aux() {"), "only with no share live");
        let s = body("async fn start_owned_share_sound(audio: &str, since: tinhat_streamer::MusicSince, starting: Option<tinhat_streamer::MusicStarting>) -> ShareSoundStart {");
        assert!(s.contains("let _starting = starting; // (marked with the pick: pending_share_take_and_mark)"), "shown as owned while it starts");
        assert!(s.contains("let live_src = tinhat_streamer::music_live_source().unwrap_or_default();"), "the same sound: from the live publish");
        assert!(s.contains("match tinhat_streamer::share_sound::on_share_start(live, audio) {"), "the shared rule decides");
        assert!(s.contains("start_music_source_since(Some(audio.to_string()), tinhat_streamer::share_sound::Owner::Screen, since)"), "started as owned, void after a stop since the press");
        // the old wrappers carry no sound
        assert!(body("pub fn share_screen(self: Pin<&mut Self>) {").contains("self.share_screen_with_sound(&QString::default());"));
    }

    /// A pick while the screen share is live is owned, decided with the call locked; otherwise it is the person's.
    #[test]
    fn a_pick_while_live_is_the_shares_own() {
        let b = body("pub fn start_share_sound(mut self: Pin<&mut Self>, node: &QString) {");
        // (12.3.1 release review #6: the start moved into spawn_share_sound, shared with a pick that replaces a share's
        // sound still starting; the same checks hold there, and start_share_sound reaches it only through them)
        // (review D1) moved from: b.contains("self.spawn_share_sound(node);") and the snapshot inside spawn_share_sound
        assert!(b.contains("self.spawn_share_sound(node, clicked);"));
        let ck = b.find("let clicked = tinhat_streamer::music_stops_now();").expect("the stops read at the click");
        assert!(ck < b.find("if !*self.sharing() || !*self.in_call() {").unwrap(), "read before the share check that authorises the start");
        let sp = body("fn spawn_share_sound(self: Pin<&mut Self>, node: String, since: tinhat_streamer::MusicSince) {");
        assert!(!sp.contains("music_stops_now()"), "never a snapshot after the decision");
        let lock = sp.find("let guard = cell.lock().await;").expect("the lock");
        let live = sp.find("let live = guard.as_ref().is_some_and(|c| c.is_sharing());").expect("live under the lock");
        let gone = sp.find("if !live {").expect("the share ended meanwhile: nothing starts");
        let start = sp.find("start_music_source_since(Some(node.clone()), owner, since).await").expect("the start");
        // the stops are read at the click, before the spawn: a Stop while this waits for the call voids it (and a
        // share that ended meanwhile can't hand its pick to the next share)
        // (review D1) moved from: sp.find("let since = tinhat_streamer::music_stops_now();") before the spawn (now the click's)
        let let_go = sp.find("drop(guard);").expect("the call is let go before the start (a Leave is never held up by it)");
        assert!(lock < live && live < gone && gone < let_go && let_go < start && !sp[start..].contains("drop(guard);"), "decided under the lock, started after it");
        assert!(sp.contains("let owner = tinhat_streamer::share_sound::owner_for_pick(live);"));
        assert!(b.contains("if !*self.sharing() || !*self.in_call() {") && !b.contains("self.start_music_source(") && !sp.contains("self.start_music_source("), "no screen share: nothing starts (never as the person's)");
    }

    /// Every controller path that ends a screen share updates the sound's state and announces the person's own sound
    /// (vectors: notice stillShared), and the call-bar stop reaches the streamer's stop_screenshare.
    #[test]
    fn every_end_path_says_what_happened_to_the_sound() {
        let st = body("pub fn stop_screen(mut self: Pin<&mut Self>) {");
        assert!(st.contains("self.as_mut().after_share_end();"), "call-bar stop / command toggle / popover stop: the UI follows");
        let pre = st.find("tinhat_streamer::teardown_owned_aux();").expect("silenced before waiting for the call");
        assert!(pre < st.find("cell.lock().await").unwrap(), "before the call lock");
        assert!(st.contains("call.stop_screenshare().await;"), "call-bar stop ends the share's sound: through stop_screenshare");
        let c = code();
        // the capture-died hook and the resize hook (its give-up branch too) end through stop_screenshare_if
        let dead = &c[c.find("// Auto-end screen shares whose capture dies on its own").unwrap()..c.find("call.set_share_dead_hook(hook);").unwrap()];
        assert!(dead.contains("if call.stop_screenshare_if(&sid).await {") && dead.contains("o.as_mut().after_share_end(); // 12.3.1"), "shared window closed");
        let resized = &c[c.find("call.set_share_dead_hook(hook);").unwrap()..c.find("call.set_share_resized_hook(hook);").unwrap()];
        let give_up = &resized[resized.find("None => {").expect("the give-up branch")..];
        assert!(give_up[..give_up.find("};").unwrap()].contains("call.stop_screenshare_if(&sid).await;"), "window kept resizing, give-up ends the share's sound: through stop_screenshare_if");
        assert!(resized.contains("o.as_mut().after_share_end(); // 12.3.1"));
        assert_eq!(c.matches("o.as_mut().set_status(QString::from(&format!(\"Share restart failed: {e}\")));\n                        o.as_mut().after_share_end(); // 12.3.1").count(), 2, "both restart failures");
        let a = body("pub fn after_share_end(mut self: Pin<&mut Self>) {");
        assert!(a.contains("match tinhat_streamer::share_sound::on_screen_end(live) {"));
        let say = &a[a.find("OnEnd::KeepAndSay => {").unwrap()..];
        assert!(say[..say.find("}\n").unwrap()].contains("set_sound_notice_rev(r.wrapping_add(1))"), "own sound survives and is announced");
    }

    /// The UI's sound state (the speaker button's label and lit state, the pill, the popover's audio line) is read from
    /// the real publish state on every tick, both ways, and every start holds the "starting" mark across its replace.
    #[test]
    fn the_sound_state_is_read_from_the_publish_state() {
        let r = body("pub fn refresh_music_state(mut self: Pin<&mut Self>) {");
        assert!(r.contains("let shown = tinhat_streamer::share_sound::sound_shown(live, tinhat_streamer::is_music_starting());"));
        assert!(r.contains("if *self.music_playing() != shown {\n            self.as_mut().set_music_playing(shown);"), "both ways, not clear-only");
        assert!(r.contains("let owned = tinhat_streamer::is_music_starting_owned() || (live && tinhat_streamer::is_music_owned());"));
        // the call bar reads the mirror through Main.qml (`app` = Main's root), which re-exposes AppCore by aliases: without
        // the alias `app.mMusicOwned` is undefined and the tip said "your sound keeps going" for every sound (12.3.1)
        let main = include_str!("../qml/Main.qml");
        assert!(main.contains("property alias mMusicOwned: core.mMusicOwned"), "Main.qml exposes the owner flag");
        let isl = include_str!("../qml/CallIsland.qml");
        for name in ["mMusicOwned", "mMusicPlaying", "mCallSharing", "mInCall"] {
            if isl.contains(&format!("app.{name}")) {
                assert!(main.contains(&format!("property alias {name}: core.{name}")) || main.contains(&format!("property bool {name}"))
                        || main.contains(&format!("readonly property bool {name}")), "CallIsland reads app.{name}: Main.qml must expose it");
            }
        }
        assert!(body("pub fn start_share_sound(mut self: Pin<&mut Self>, node: &QString) {").contains("self.spawn_share_sound(node, clicked);"));
        for sig in ["pub fn start_music(mut self: Pin<&mut Self>, url: &QString) {", "pub fn start_music_source(mut self: Pin<&mut Self>, node: &QString) {",
                    "fn spawn_share_sound(self: Pin<&mut Self>, node: String, since: tinhat_streamer::MusicSince) {"] {
            let b = body(sig);
            let mark = b.find("let starting = tinhat_streamer::music_starting").unwrap_or_else(|| panic!("{sig}: no starting mark"));
            let spawn = b.find("runtime().spawn(async move {").unwrap();
            assert!(mark < spawn && b[spawn..].contains("let _starting = starting;"), "{sig}: taken before the spawn, held by the task");
        }
        let o = body("async fn start_owned_share_sound(audio: &str, since: tinhat_streamer::MusicSince, starting: Option<tinhat_streamer::MusicStarting>) -> ShareSoundStart {");
        assert!(o.contains("let _starting = starting;"));
        // AppCore reads it on every tick
        let core = include_str!("../qml/AppCore.qml");
        assert!(core.contains("callctl.refreshMusicState()") && core.contains("mMusicPlaying = callctl.musicPlaying\n            mMusicOwned = callctl.musicOwned"));
    }

    /// 12.3.1 (release review #6): "No audio" or another sound picked while a share start is on its way. 12.3.0
    /// started the sound at the press, so "No audio" stopped it; the fix starts it after the video, and the popover's
    /// pick (gated on a playing sound) did nothing: the deselected sound went out with the video. Now the share takes
    /// the LAST pick, and a pick while its sound starts voids that start and replaces it.
    #[test]
    fn a_pick_while_the_share_starts_is_what_goes_out() {
        for sig in ["pub fn share_screen_with_sound(", "pub fn share_screen_source_with_sound("] {
            let b = body(sig);
            let since = b.find("let since = tinhat_streamer::music_stops_now();").unwrap();
            let begin = b.find("let pending = pending_share_begin(&audio, since);").unwrap_or_else(|| panic!("{sig}: the pending pick at the press"));
            let spawn = b.find("crate::bridge::runtime().spawn(").unwrap();
            assert!(since < begin && begin < spawn, "{sig}: registered at the press");
            let take = b.find("let (audio, since, starting) = pending_share_take_and_mark(&pending, since);").unwrap_or_else(|| panic!("{sig}: the take"));
            let let_go = take + b[take..].find("drop(guard);").unwrap();
            assert!(let_go < b.find("let sound = start_owned_share_sound(").unwrap() && !b[b.find("o.as_mut().set_sharing(true);").unwrap()..take].contains("drop(guard);"),
                "{sig}: the pick taken while the call is still held, the call let go before the sound starts");
            let sound = b.find("let sound = start_owned_share_sound(&audio, since, starting).await;").unwrap();
            let sharing = b.find("o.as_mut().set_sharing(true);").unwrap();
            assert!(sharing < take && take < sound, "{sig}: the pick is read only once the video is out, right before its start");
        }
        // the take and the mark in one step under the pending lock; a pick checks both under the same lock
        let t = body("fn pending_share_take_and_mark(");
        let lock = t.find("let mut p = pending_share().lock().unwrap();").unwrap();
        // (astra D) a mark only for a sound: "No audio" is never shown as sharing
        let mark = t.find("let starting = (!audio.is_empty()).then(|| tinhat_streamer::music_starting_owned(&since));").unwrap();
        assert!(lock < mark && !t[lock..mark].contains("drop(p)"), "marked under the lock");
        // (astra D) the one pick of every press on its way: a second Start press can't bring back the pressed sound
        assert!(t.contains("Some(x) if x.gen == g.0 => (x.audio, x.since),"), "the last pick of the presses on their way together");
        assert!(t.contains("(String::new(), since)"), "its pick taken by another press's share: no sound, never the pressed one");
        let bg = body("fn pending_share_begin(");
        // (release review 6b) moved from: "Some(x) => (x.gen, x.presses + 1)," / "None => (N.fetch_add(…) + 1, 1),"
        assert!(bg.contains("Some(x) if since.session().is_some() && x.since.session() == since.session() => (x.gen, x.presses + 1),"), "a second press of the same call joins the pick (newest choice)");
        assert!(bg.contains("_ => (N.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1, 1),"), "a press after the pick was taken, or after a call left with its picker open: a new one");
        let pp = body("pub fn pick_pending_share_sound(mut self: Pin<&mut Self>, node: &QString) -> bool {");
        assert!(pp.contains("let here = tinhat_streamer::music_stops_now().session();") && pp.contains("if let Some(x) = p.as_mut().filter(|x| here.is_some() && x.since.session() == here) {"), "(6b) a pick goes only to a share start of this call");
        let p = body("pub fn pick_pending_share_sound(mut self: Pin<&mut Self>, node: &QString) -> bool {");
        let plock = p.find("let mut p = pending_share().lock().unwrap();").unwrap();
        let upd = p.find("x.audio = node.clone();").unwrap();
        // (astra D) never a fresh `since` (it forgave a stop since the press, and moved the start to the call now)
        assert!(!p.contains("x.since = tinhat_streamer::music_stops_now();"), "the press's stops and call are kept");
        let own = p.find("let stopped = node.is_empty() && (tinhat_streamer::is_music_starting() || tinhat_streamer::is_music_playing());").expect("No audio stops the sound starting or going out (12.3.0), the marks read first");
        let fwd = p.find("tinhat_streamer::mark_music_stop_for_pick(&mut x.since);").expect("only that stop forgiven");
        let unlock = p.find("drop(p);").unwrap();
        let down = p.find("tinhat_streamer::teardown_music_after_pick();").expect("the sound taken down");
        assert!(fwd < unlock && unlock < down, "marked under the lock, taken down after it (it can wait on the pipeline)");
        let inflight = p.find("tinhat_streamer::is_music_starting_owned()").unwrap();
        let closes = p.find("};
        if !starting {").unwrap();
        assert!(plock < upd && upd < own && own < fwd && fwd < inflight && inflight < closes, "pending or starting: both read under the lock");
        // (review D1) moved from: p.find("self.as_mut().stop_music();") and p.find("self.spawn_share_sound(node);")
        let ck = p.find("let clicked = tinhat_streamer::music_stops_now();").expect("the stops read at the click");
        assert!(ck < plock, "read before the state that authorises a start");
        let stop = p.find("let mut since = clicked;\n        tinhat_streamer::mark_music_stop_for_pick(&mut since);").expect("only this stop forgiven");
        let start = p.find("self.spawn_share_sound(node, since);").unwrap();
        assert!(closes < stop && stop < start && p.contains("if !node.is_empty() {"), "the start in flight is voided first, then the new pick (none for No audio)");
        // the guard ends the pending pick whatever way the start ends, and only its own
        let g = body("fn drop(&mut self) {\n        let mut p = pending_share().lock().unwrap();");
        assert!(g.contains("x.presses = x.presses.saturating_sub(1);") && g.contains("if x.presses == 0 {"), "kept while another press is on its way");
        assert!(g.contains("if let Some(x) = p.as_mut().filter(|x| x.gen == self.0) {"), "an older press's end never counts down a newer pick");
        // (release review #6a) the popover hands every pick to the controller, which asks the pending pick first and
        // then decides from the real state (moved from: the popover asked pickPendingShareSound first, then decided from
        // app.mMusicPlaying / live itself)
        let pop = include_str!("../qml/StreamPopover.qml");
        let f = pop.find("function chooseAudio(id) {").unwrap();
        let fb = &pop[f..f + pop[f..].find("\n    }\n").unwrap()];
        assert!(fb.contains("ctl.chooseShareSound(id)"), "the popover hands the pick over");
        for copy in ["app.mMusicPlaying", "app.mCallSharing", "if (live)", "pickPendingShareSound", "stopMusic", "startShareSound", "startMusicSource"] {
            assert!(!fb.contains(copy), "chooseAudio decides from the UI's copy again: {copy}");
        }
        let ch = body("pub fn choose_share_sound(mut self: Pin<&mut Self>, node: &QString) {");
        let ask = ch.find("if self.as_mut().pick_pending_share_sound(node) {").expect("the pending pick first");
        // (review D1) the stops at the click, read before any state that authorises a start
        let clicked = ch.find("let clicked = tinhat_streamer::music_stops_now();").expect("the click's snapshot");
        assert!(clicked < ask, "the snapshot before the decision");
        let real = ch.find("let going_out = tinhat_streamer::is_music_starting() || tinhat_streamer::is_music_playing();").expect("the real state, the marks first");
        let rule = ch.find("tinhat_streamer::share_sound::on_pick(false, false, going_out, &node)").expect("the shared rule decides");
        assert!(ask < real && real < rule, "pending first, then the real state, then the rule");
        assert!(!ch.contains("self.music_playing()") && !ch.contains("self.sharing()"), "never the UI's copy");
        assert!(ch.contains("OnPick::Stop => {") && ch[ch.find("OnPick::Stop => {").unwrap()..].contains("self.as_mut().stop_music();"), "No audio stops");
        // (review D1) moved from: ch.contains("self.spawn_pick_sound(node);")
        assert!(ch.contains("self.spawn_pick_sound(node, clicked);"), "another sound replaces, with the click's snapshot");
        // (release review i) moved from: body("fn spawn_pick_sound(mut self: Pin<&mut Self>, node: String) {") and
        // sp.find("self.as_mut().stop_music();") first (the old sound's teardown on the UI thread, up to 1.5 s)
        let sp = body("fn spawn_pick_sound(self: Pin<&mut Self>, node: String, clicked: tinhat_streamer::MusicSince) {");
        let spawn = sp.find("crate::bridge::runtime().spawn(async move {").unwrap();
        let click = &sp[..spawn];
        // (review D1) moved from: click.find("tinhat_streamer::void_music_starts();") then a fresh
        // click.find("let since = tinhat_streamer::music_stops_now();") (a snapshot after the decision)
        let since = click.find("let mut since = clicked;").expect("the click's snapshot");
        let mark = click.find("let token = tinhat_streamer::void_music_starts_for_pick(&mut since);").expect("every older start void at the click, only this stop forgiven");
        assert!(!sp.contains("music_stops_now()"), "never a snapshot after the decision");
        // the pick handler does not block: no teardown, no stop and no call lock on the UI thread
        assert!(!click.contains("stop_music") && !click.contains("teardown") && !click.contains(".lock()"), "the click only marks");
        let down = sp.find("tokio::task::spawn_blocking(move || tinhat_streamer::teardown_music_for_pick(&token)).await;").expect("the old sound torn down in the worker");
        let lock = sp.find("let guard = cell.lock().await;").unwrap();
        let live = sp.find("let live = guard.as_ref().is_some_and(|c| c.is_sharing());").expect("the owner from the real share, under the lock");
        // (release review i) moved from: sp.find("let owner = tinhat_streamer::share_sound::owner_for_pick(live);")
        let owner = sp.find("let Some(owner) = tinhat_streamer::share_sound::pick_starts(live, since.screen_stopped_since()) else {").expect("a share ended since the click: nothing starts");
        let let_go = sp.find("drop(guard);").unwrap();
        let start = sp.find("start_music_source_since(Some(node.clone()), owner, since).await").unwrap();
        assert!(since < mark && mark < spawn && spawn < down && down < lock && lock < live && live < owner && owner < let_go && let_go < start,
            "mark, stops read, then in the worker: teardown, owner under the lock, start after it");
        assert!(!sp.contains("self.sharing()"), "the owner never from the UI's copy");
    }

    /// 12.3.1 (release review #8): the sound's name follows the live publish, not a saved pick that was refused.
    #[test]
    fn the_sounds_name_is_the_one_going_out() {
        let r = body("pub fn refresh_music_state(mut self: Pin<&mut Self>) {");
        let at = r.find("if live && !tinhat_streamer::is_music_starting() {").expect("the live name");
        assert!(r[at..].contains("if let Some(src) = tinhat_streamer::music_live_source() {") && r[at..].contains("self.as_mut().set_music_source_name(QString::from(&src));"));
    }

    /// One start = one sound publish (measured on 12.3.0: two within a second, the second from a "pending" pick the
    /// stale flag produced). Each start path calls the sound start exactly once, and the popover sends one call.
    #[test]
    fn one_start_publishes_the_sound_once() {
        for sig in ["pub fn share_screen_with_sound(", "pub fn share_screen_source_with_sound("] {
            let b = body(sig);
            assert_eq!(b.matches("start_owned_share_sound(&audio, since, starting)").count(), 1, "{sig}");
            assert_eq!(b.matches("start_music_source").count(), 0, "{sig}");
        }
        let o = body("async fn start_owned_share_sound(audio: &str, since: tinhat_streamer::MusicSince, starting: Option<tinhat_streamer::MusicStarting>) -> ShareSoundStart {");
        assert_eq!(o.matches("start_music_source_since(").count(), 1);
        let pop = include_str!("../qml/StreamPopover.qml");
        let ss = &pop[pop.find("function startShare() {").unwrap()..];
        let ss = &ss[..ss.find("\n    }\n").unwrap()];
        assert!(!ss.contains("startMusicSource"), "the popover never starts the sound beside the screen share");
        assert_eq!(ss.matches("ctl.").count(), 3, "one call per branch: list, portal, live pick");
    }

    /// 12.3.1: a share is bound to the call Share was pressed in: read at the press, checked with the call locked before
    /// the publish; a mismatch closes the capture and says so (vectors word shareCallChanged).
    #[test]
    fn a_share_confirmed_after_the_call_changed_starts_nothing() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../testvectors/share-sound/vectors.json")).unwrap();
        assert_eq!(super::SHARE_CALL_CHANGED_STATUS, v["words"]["shareCallChanged"].as_str().unwrap());
        assert_eq!(super::share_failed_status(super::SHARE_CALL_CHANGED_STATUS), super::SHARE_CALL_CHANGED_STATUS, "its own words, not 'Share failed: …'");
        for sig in ["pub fn share_screen_with_sound(", "pub fn share_screen_source_with_sound("] {
            let b = body(sig);
            // (release review 6b) moved from: "let bound = tinhat_streamer::capture_lease::session();" (now the press's own snapshot)
            let bound = b.find("let bound = since.session();").unwrap_or_else(|| panic!("{sig}: bound at the press"));
            assert!(bound < b.find("crate::bridge::runtime().spawn(").unwrap(), "{sig}: read at the press, not when the picker answers");
            let lock = b.find("let mut guard = cell.lock().await;").unwrap();
            let check = b.find("if !tinhat_streamer::share_sound::share_still_bound(bound, call_now, tinhat_streamer::capture_lease::session()) {").unwrap_or_else(|| panic!("{sig}: the binding check"));
            let publish = b.find("call.publish_screenshare(screencast)").unwrap();
            assert!(lock < check && check < publish, "{sig}: checked with the call locked, before the publish");
            let branch = &b[check..publish];
            assert!(branch.contains("let call_now = guard.as_ref().map(|c| c.capture_session());") || b[lock..check].contains("let call_now = guard.as_ref().map(|c| c.capture_session());"));
            assert!(branch.contains("screencast.close()") && branch.contains("return Err(SHARE_CALL_CHANGED_STATUS.to_string());"), "{sig}: the capture closed, the person told");
            // a second press that waited while another share went live starts nothing: no video, no sound
            let second = b.find("if call.is_sharing() {").unwrap_or_else(|| panic!("{sig}: the second-press check"));
            assert!(check < second && second < publish, "{sig}: checked with the call locked, before the publish");
            let sb = &b[second..publish];
            assert!(sb.contains("screencast.close()") && sb.contains("return Ok(());"), "{sig}: its capture closed, nothing started (its sound neither)");
        }
    }

    /// Fail closed: the streamer's count of unconfirmed stops becomes the vectors' notConfirmed words.
    #[test]
    fn an_unconfirmed_stop_is_told_in_the_shared_words() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../testvectors/share-sound/vectors.json")).unwrap();
        assert_eq!(super::SOUND_NOT_CONFIRMED_STATUS, v["words"]["notConfirmed"].as_str().unwrap());
        let r = body("pub fn refresh_music_state(mut self: Pin<&mut Self>) {");
        assert!(r.contains("let rev = tinhat_streamer::aux_unconfirmed_rev();"));
        assert!(r.contains("self.as_mut().set_status(QString::from(SOUND_NOT_CONFIRMED_STATUS));"));
    }

    /// The vectors' stop matrix, case by case, tied to the code path each step takes (a case fails by name when its path
    /// lost the coupling; the rule itself is unit-tested in the streamer's share_sound.rs).
    #[test]
    fn each_vector_case_has_its_code_path() {
        let v: serde_json::Value = serde_json::from_str(include_str!("../../../testvectors/share-sound/vectors.json")).unwrap();
        let c = code();
        let st = include_str!("../../streamer/src/call.rs");
        let stop_body = {
            let at = st.find("pub async fn stop_screenshare(&mut self) {").unwrap();
            &st[at..at + st[at..].find("\n    }\n").unwrap()]
        };
        let stop_ends_sound = stop_body.find("teardown_owned_aux();").is_some_and(|t| t < stop_body.find("self.screenshare.take()").unwrap_or(0));
        let isl = include_str!("../qml/CallIsland.qml");
        let pop = include_str!("../qml/StreamPopover.qml");
        let acts = include_str!("../qml/ActionsHost.qml");
        for case in v["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            for step in case["steps"].as_array().unwrap() {
                let step = step.as_str().unwrap();
                let op = step.split(':').next().unwrap();
                let ok = match op {
                    "callBarStop" => isl.contains("if (app.mCallSharing) app.callctl.stopScreen()") && stop_ends_sound,
                    "commandToggle" => acts.contains("case \"call.screenShare.toggle\": if (app.mCallSharing) app.callctl.stopScreen();") && stop_ends_sound,
                    "popoverStop" => pop.contains("onClicked: { if (pop.live) pop.ctl.stopScreen(); else if (pop.app.mMusicPlaying) pop.ctl.stopMusic(); pop.close() }") && stop_ends_sound,
                    "windowClosed" | "captureDied" | "systemStop" | "resizeGiveUp" => c.matches("call.stop_screenshare_if(&sid).await").count() >= 2 && stop_ends_sound,
                    "shareWithSound" | "shareFails" | "portalCancel" => c.matches("share_start_failed_sound(&result, since, &pending).await;").count() == 2 && pop.contains("ctl.shareScreenWithSound(sound)"),
                    // (release review #6a) moved from: pop.contains("if (live) ctl.startShareSound(id); else ctl.startMusicSource(id)")
                    "pickWhileLive" | "pick" => pop.contains("ctl.chooseShareSound(id)") && c.contains("tinhat_streamer::share_sound::on_pick(") && c.contains("fn spawn_pick_sound("),
                    // (release review i) the pick's start, run late: the share it was picked for ended since the click ⇒ nothing
                    "pickLate" | "startRuns" => c.contains("fn spawn_pick_sound(") && c.contains("pick_starts(live, since.screen_stopped_since())"),
                    // (review D1/E4) the click's stops read before the handler's decision, passed to the start
                    "pickClick" | "pickHandler" => c.contains("let clicked = tinhat_streamer::music_stops_now();") && c.contains("self.spawn_pick_sound(node, clicked);"),
                    "sharePress" => pop.contains("ctl.shareScreenWithSound(sound)") && c.matches("let pending = pending_share_begin(&audio, since);").count() == 2,
                    // (release review #6a) moved from: pop.contains("if (ctl.pickPendingShareSound(id)) return")
                    "pickWhileStarting" => pop.contains("ctl.chooseShareSound(id)") && c.contains("if self.as_mut().pick_pending_share_sound(node) {"),
                    "videoOut" => c.matches("pending_share_take_and_mark(&pending, since)").count() == 2,
                    // the start-failure branch ends the pending pick with its guard (no sound) and any owned sound
                    "videoFails" => c.matches("share_start_failed_sound(&result, since, &pending).await;").count() == 2 && c.contains("impl Drop for PendingShareGuard {"),
                    // (release review 6b) a press whose picker stayed open across a Leave: neither its pick nor its failure reaches the next call
                    "leavePickerOpen" | "staleFails" | "staleVideoOut" => c.contains("if let Some(x) = p.as_mut().filter(|x| here.is_some() && x.since.session() == here) {")
                        && c.contains("|| pending_share_others(attempt) {") && c.matches("let bound = since.session();").count() == 2,
                    _ => true, // restart branches: share_sound_source_tests in call.rs; leave: close drains every slot
                };
                assert!(ok, "vector case \"{name}\": step {step} lost its code path");
            }
        }
    }
}

/// tile-avatars (2026-12-17): the call tiles follow a picture / name change and the join's late pictures without anyone
/// leaving (Tin Hat Web: src/features/calls/persona.wiring.test.ts, the same behaviour).
#[cfg(test)]
mod tile_avatars_tests {
    // review r1: the coalescer never loses the last request and keeps the LATEST room (two atomics lost it; the room of
    // a coalesced request was dropped, so room B's join could run room A's refresh again)
    // review r2: what a refresh publishes is checked against the active call UNDER its lock: a refresh for call A writes
    // nothing while call B is active (A's per-room pictures must never show in B's call); between calls it may write
    #[test]
    fn persona_commit_writes_only_for_the_active_call() {
        let set = |r: Option<&str>| super::set_active_call(r.map(|x| x.to_string()));
        let gen = || super::CALL_GEN.load(std::sync::atomic::Ordering::SeqCst);
        let mut wrote = 0;
        set(Some("!b:x"));
        let in_b = gen();
        assert!(!super::persona_commit("!a:x", in_b, || wrote += 1), "another call is active");
        assert_eq!(wrote, 0);
        assert!(super::persona_commit("!b:x", in_b, || wrote += 1));
        // left and joined the SAME room again: the first call's refresh writes nothing (review r3)
        set(None);
        set(Some("!b:x"));
        assert!(!super::persona_commit("!b:x", in_b, || wrote += 1), "a refresh of the call before");
        assert!(super::persona_commit("!b:x", gen(), || wrote += 1));
        set(None);
        assert!(super::persona_commit("!a:x", gen(), || wrote += 1), "between calls");
        assert_eq!(wrote, 3);
    }

    #[test]
    fn persona_queue_keeps_the_latest_room_and_never_loses_a_request() {
        let mut q = super::PersonaQueue::default();
        assert!(q.push("!a:x"), "the first request starts the worker");
        assert!(!q.push("!a:x"), "one runs: no second worker");
        assert!(!q.push("!b:x"));
        assert_eq!(q.next().as_deref(), Some("!b:x"), "the latest room wins");
        assert_eq!(q.next(), None, "nothing left: idle in the same step");
        assert!(q.push("!c:x"), "a request after idling starts the worker again (never left pending with nobody)");
        assert_eq!(q.next().as_deref(), Some("!c:x"));
        assert_eq!(q.next(), None);
        assert!(!q.running && q.pending.is_none());
    }
    use super::*;

    #[test]
    fn built_tiles_take_the_current_name_and_picture() {
        let who = "@tile-avatars-apply:example.org";
        call_names().lock().unwrap().insert(who.into(), "Old Name".into());
        call_avatars().lock().unwrap().insert(who.into(), "file:///old.png".into());
        let mut raw = vec![serde_json::json!({"participant": format!("{who}:DEVICEA"), "name": "Old Name", "avatar": "file:///old.png"})];
        // the picture is removed and the name changes after the tiles were built
        call_names().lock().unwrap().insert(who.into(), "New Name".into());
        call_avatars().lock().unwrap().remove(who);
        apply_persona(&mut raw);
        assert_eq!(raw[0]["name"], "New Name");
        assert_eq!(raw[0]["avatar"], "", "a removed picture leaves the tile (initials), never the old one");
        call_avatars().lock().unwrap().insert(who.into(), "file:///new.png".into());
        apply_persona(&mut raw);
        assert_eq!(raw[0]["avatar"], "file:///new.png");
        // the self tile keeps its "You" label and takes our own picture
        call_avatars().lock().unwrap().insert("You".into(), "file:///me.png".into());
        let mut me = vec![serde_json::json!({"participant": "You", "name": "You", "avatar": ""})];
        apply_persona(&mut me);
        assert_eq!(me[0]["avatar"], "file:///me.png");
        assert_eq!(me[0]["name"], "You");
        call_names().lock().unwrap().remove(who);
        call_avatars().lock().unwrap().remove(who);
    }

    #[test]
    fn the_refresh_reaches_built_tiles_and_follows_the_sync() {
        let all = include_str!("call_ctl.rs");
        let ctl = &all[..all.find("\n#[cfg(test)]").expect("the tests")];
        let body = |name: &str| {
            let s = &ctl[ctl.find(name).unwrap_or_else(|| panic!("{name}"))..];
            // up to the next top-level item
            let end = ["\nfn ", "\npub(crate) fn ", "\nasync fn ", "\npub fn ", "\nstatic ", "\n/// "].iter().filter_map(|p| s[1..].find(p)).min().unwrap_or(s.len() - 1);
            &s[..end + 1]
        };
        // the poll re-applies names + pictures when they moved (the join built tiles before the pictures arrived)
        let poll = body("fn desired_tiles_for_poll()");
        assert!(poll.contains("PERSONA_REV.load(") && poll.contains("apply_persona(raw)"), "the poll follows PERSONA_REV");
        // a member change in the call room refreshes them (a global profile change is a new member event per room)
        let sync = body("pub(crate) fn rotation_on_sync(");
        assert!(sync.contains("request_persona_refresh(room.as_str())"));
        // the refresh bumps the revision, removes a picture that is gone, fetches several at once and retries
        let refresh = body("async fn refresh_call_names(");
        assert!(refresh.matches("PERSONA_REV.fetch_add(").count() >= 3);
        assert!(refresh.contains("amap.remove(uid)"), "a removed picture is dropped");
        assert!(refresh.contains(".buffer_unordered(6)"));
        assert!(refresh.contains("schedule_persona_retry(room_id, retry_in)"), "a failed fetch is tried again");
        assert!(refresh.matches("persona_still_for(room_id)").count() >= 2, "nothing is published for a call left behind");
        assert!(refresh.matches("persona_commit(room_id, gen, ||").count() >= 3, "every write is checked under the active-call lock");
        assert!(refresh.matches("persona_heal(room_id, gen)").count() >= 3, "a stale refresh hands over to the active call");
        assert!(refresh.contains("crate::persona::picture_for(") && refresh.contains("crate::persona::name_for("));
        // the tiles are built with the revision read BEFORE the names + pictures
        let build = body("fn build_tiles(");
        assert!(build.find("let persona_at_build = PERSONA_REV.load(").unwrap() < build.find("name_for(").unwrap_or(usize::MAX).min(build.find("avatar_for(").unwrap_or(usize::MAX)));
    }

    #[test]
    fn my_own_picture_follows_the_sync_and_retries() {
        let br = include_str!("bridge.rs");
        assert!(br.contains("crate::settings::my_persona_on_sync(&client, &response);"));
        let st = include_str!("settings.rs");
        let st = &st[..st.find("\n#[cfg(test)]").unwrap_or(st.len())];
        assert!(st.contains("crate::persona::sync_touches_member(response, &me)"));
        assert!(st.contains("crate::persona::retry_delay_seconds(kind, attempts)"));
        // a failed fetch keeps what is shown (only a resolved picture or "none" is published)
        assert!(st.contains("if let Some(h) = http {"));
        // review r2/r3: never the old account's profile on a new one; a failed profile REQUEST has its own backoff and
        // leaves a failing picture's deadline alone
        assert!(st.contains("!= Some(who.as_str()) {\n                    return;"));
        assert!(st.contains("profile_retry = Some(crate::persona::classify_failure("));
        assert!(!st.contains("String::new()));\n                    (None, None)"), "a profile error must not reset the picture's backoff");
    }

    #[test]
    fn a_failed_picture_is_tried_again_soon_not_after_an_hour() {
        let m = "mxc://example.org/tile-avatars-transient";
        crate::bridge::note_avatar_failure(m, 503);
        let wait = crate::bridge::avatar_retry_in(m);
        assert!((1..=2).contains(&wait), "transient: 2 s, got {wait}");
        let p = "mxc://example.org/tile-avatars-permanent";
        crate::bridge::note_avatar_failure(p, 404);
        assert!(crate::bridge::avatar_retry_in(p) > 60);
        assert_eq!(crate::bridge::avatar_retry_in("mxc://example.org/never-failed"), 0);
    }
}
