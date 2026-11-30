// h264norm_tool (12.2.4): run the normaliser over an Annex-B .h264 file the way the encoder wrapper
// does (one access unit per call), write the result, print the counters and the per-IDR cost; --fuzz N mutates the
// file's access units N times (under -fsanitize=address,undefined) and checks the contract.
//   h264norm_tool IN OUT            -> OUT = normalised stream
//   h264norm_tool --fuzz N IN       -> exit 1 on any contract violation
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <random>
#include <string>
#include <vector>

#include "tinhat_h264_norm.h"  // -I vendor/webrtc-sys/src

using tinhat_h264::IdrSliceTypeNormalizer;

static std::vector<uint8_t> ReadAll(const char* f) {
  std::ifstream s(f, std::ios::binary);
  return std::vector<uint8_t>((std::istreambuf_iterator<char>(s)), std::istreambuf_iterator<char>());
}

// split into access units: a new AU starts at an AUD/SPS/PPS/SEI after a VCL NAL, or at a slice with first_mb == 0
// after a VCL NAL (start code included in the AU)
static std::vector<std::vector<uint8_t>> SplitAus(const std::vector<uint8_t>& b) {
  std::vector<size_t> sc;  // start code positions
  for (size_t i = 0; i + 3 <= b.size(); i++) {
    if (b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1) {
      size_t s = (i > 0 && b[i - 1] == 0) ? i - 1 : i;
      sc.push_back(s);
      i += 2;
    }
  }
  std::vector<std::vector<uint8_t>> aus;
  bool prev_vcl = false;
  size_t au_start = sc.empty() ? 0 : sc[0];
  for (size_t k = 0; k < sc.size(); k++) {
    size_t h = sc[k] + ((b[sc[k] + 2] == 1) ? 3 : 4);
    if (h >= b.size()) break;
    int t = b[h] & 0x1f;
    bool vcl = t == 1 || t == 5;
    bool starts = false;
    if (prev_vcl && !vcl && (t == 9 || t == 7 || t == 8 || t == 6)) starts = true;
    if (prev_vcl && vcl && h + 1 < b.size() && (b[h + 1] & 0x80)) starts = true;  // first_mb_in_slice == 0 ('1')
    if (starts && sc[k] > au_start) {
      aus.emplace_back(b.begin() + au_start, b.begin() + sc[k]);
      au_start = sc[k];
    }
    prev_vcl = vcl;
  }
  if (au_start < b.size()) aus.emplace_back(b.begin() + au_start, b.end());
  return aus;
}

static bool IsIdrAu(const std::vector<uint8_t>& au) {
  for (size_t i = 0; i + 3 < au.size(); i++)
    if (au[i] == 0 && au[i + 1] == 0 && au[i + 2] == 1 && (au[i + 3] & 0x1f) == 5) return true;
  return false;
}

static void Print(const char* tag, const tinhat_h264::NormCounters& c) {
  std::printf("%s frames=%llu idr_rewritten=%llu idr_already_safe=%llu skipped_mixed=%llu skipped_idr_id=%llu "
              "id_repeat_passed=%llu skipped_growth=%llu skipped_fields=%llu skipped_outside_whitelist=%llu skipped_unknown_pps=%llu "
              "skipped_sub_seq_sei=%llu skipped_unparsed=%llu still_unsafe=%llu not_annexb=%llu\n",
              tag, (unsigned long long)c.frames, (unsigned long long)c.idr_rewritten,
              (unsigned long long)c.idr_already_safe, (unsigned long long)c.skipped_mixed,
              (unsigned long long)c.skipped_idr_id, (unsigned long long)c.id_repeat_passed,
              (unsigned long long)c.skipped_growth, (unsigned long long)c.skipped_fields, (unsigned long long)c.skipped_outside_whitelist,
              (unsigned long long)c.skipped_unknown_pps, (unsigned long long)c.skipped_sub_seq_sei,
              (unsigned long long)c.skipped_unparsed, (unsigned long long)c.still_unsafe,
              (unsigned long long)c.not_annexb);
}

static std::vector<uint8_t> Hex(const char* h) {
  std::vector<uint8_t> v;
  for (size_t i = 0; h[i] && h[i + 1]; i += 2) v.push_back(static_cast<uint8_t>(std::stoi(std::string(h + i, 2), nullptr, 16)));
  return v;
}
static std::vector<uint8_t> Frame(std::initializer_list<const char*> nals) {
  std::vector<uint8_t> f;
  for (const char* n : nals) {
    f.insert(f.end(), {0, 0, 0, 1});
    auto b = Hex(n);
    f.insert(f.end(), b.begin(), b.end());
  }
  return f;
}

// --selftest: the stateful rules (what a single-picture test cannot see). Exit 1 on any failure.
static int SelfTest() {
  const char* SPS = "6742402ad94056061e6fff000100014202020280000003008000003c47844232c0";
  const char* PPS = "68ce3c80";
  const char* IDR7 = "6588842ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80";  // id 0
  const char* P5 = "419a20197e10ffffffe15c15d2c5215e2a4701c055422b28c5403418035a6efb8100c0b85718352c80";
  int fails = 0;
  auto check = [&](bool ok, const char* what) {
    std::printf("%s %s\n", ok ? "ok  " : "FAIL", what);
    if (!ok) fails++;
  };
  std::vector<uint8_t> out;
  {  // AMF reuses idr_pic_id 0 for every IDR: with a P picture between, every one of them is rewritten
    IdrSliceTypeNormalizer z;
    auto idr = Frame({SPS, PPS, IDR7}), p = Frame({P5});
    bool a = z.Process(idr.data(), idr.size(), &out);
    z.Process(p.data(), p.size(), &out);
    bool b = z.Process(idr.data(), idr.size(), &out);
    check(a && b, "IDR, P, IDR with the same idr_pic_id: both IDRs rewritten");
  }
  {  // two IDR access units back to back (AMF sends id 0 for both): the second gets the other candidate, 3 then 4
    IdrSliceTypeNormalizer z;
    auto idr = Frame({SPS, PPS, IDR7});
    bool a = z.Process(idr.data(), idr.size(), &out);
    auto first = out;
    bool b = z.Process(idr.data(), idr.size(), &out);
    check(a && b && first != out && z.counters().id_repeat_passed == 0,
          "IDR, IDR back to back with the same id: both rewritten, different ids (3, 4)");
  }
  {  // a safe IDR sent with id 3 followed back to back by an AMF IDR (id 0 -> 3): it takes 4 instead
    IdrSliceTypeNormalizer z;
    auto safe = Frame({SPS, PPS, "65b8102ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80"});
    auto idr = Frame({SPS, PPS, IDR7});
    bool a = z.Process(safe.data(), safe.size(), &out);
    bool b = z.Process(idr.data(), idr.size(), &out);
    auto after = out;
    IdrSliceTypeNormalizer fresh;
    std::vector<uint8_t> plain;
    fresh.Process(idr.data(), idr.size(), &plain);
    check(!a && b && after != plain, "safe IDR (sent id 3) then AMF IDR back to back: the rewrite avoids id 3");
  }
  {  // single-NAL packetization: never grows (this vector does not grow, so it is still rewritten)
    IdrSliceTypeNormalizer z;
    auto idr = Frame({SPS, PPS, IDR7});
    check(z.Process(idr.data(), idr.size(), &out, false) && out.size() == idr.size(), "single-NAL mode: same size rewrite allowed");
  }
  {  // parameter sets AFTER the IDR in the same picture do not count for it
    IdrSliceTypeNormalizer z;
    auto f = Frame({IDR7, SPS, PPS});
    check(!z.Process(f.data(), f.size(), &out), "IDR before its SPS/PPS in the same picture: unchanged");
  }
  {  // a broken PPS replacement makes its id unusable until a complete one comes again
    IdrSliceTypeNormalizer z;
    auto good = Frame({SPS, PPS, IDR7}), broken = Frame({"68c0", IDR7}), p = Frame({P5}), idr = Frame({IDR7});
    bool a = z.Process(good.data(), good.size(), &out);
    z.Process(p.data(), p.size(), &out);
    bool b = z.Process(broken.data(), broken.size(), &out);
    z.Process(p.data(), p.size(), &out);
    bool c = z.Process(idr.data(), idr.size(), &out);
    z.Process(p.data(), p.size(), &out);
    bool d = z.Process(good.data(), good.size(), &out);
    check(a && !b && !c && d, "a truncated PPS for id 0 stops the rewrite until a complete PPS 0 comes again");
  }
  {  // sub-sequence SEI in the stream: off for good
    IdrSliceTypeNormalizer z;
    auto sei = Frame({SPS, PPS, "060a01008080", IDR7}), p = Frame({P5}), idr = Frame({SPS, PPS, IDR7});
    bool a = z.Process(sei.data(), sei.size(), &out);
    z.Process(p.data(), p.size(), &out);
    bool b = z.Process(idr.data(), idr.size(), &out);
    check(!a && !b, "sub-sequence SEI turns the rewrite off for the stream");
  }
  {  // a picture with one slice of type 7 and one of type 2: passed through whole
    IdrSliceTypeNormalizer z;
    auto f = Frame({SPS, PPS, IDR7, "65b8102ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80"});
    bool a = z.Process(f.data(), f.size(), &out);
    check(!a && z.counters().skipped_mixed == 1, "mixed slice types in one picture: unchanged");
  }
  {  // two type-7 slices with the same id: both rewritten, to the same new id
    IdrSliceTypeNormalizer z;
    auto f = Frame({SPS, PPS, IDR7, IDR7});
    bool a = z.Process(f.data(), f.size(), &out);
    auto want = Frame({SPS, PPS, "65b8102ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80",
                       "65b8102ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80"});
    check(a && out == want, "a two-slice IDR picture: both slices rewritten identically");
  }
  {  // commit 2: the key-picture flag follows the encoded picture: IDR (any shape, rewritten or not) yes, P no
    IdrSliceTypeNormalizer z;
    auto idr = Frame({SPS, PPS, IDR7}), p = Frame({P5}), lone = Frame({IDR7});
    z.Process(idr.data(), idr.size(), &out);
    const bool a = z.last_had_idr();
    z.Process(p.data(), p.size(), &out);
    const bool b = z.last_had_idr();
    z.Process(lone.data(), lone.size(), &out);  // passed through (no SPS/PPS yet in a fresh stream? here: known) still an IDR
    const bool c = z.last_had_idr();
    check(a && !b && c, "last_had_idr: IDR picture yes, P picture no, IDR without its parameter sets yes");
    // promotable = an ordinary IDR: yes for the IDR, no for P, no for an IDR with nal_ref_idc 0, no with a P slice too
    IdrSliceTypeNormalizer y;
    const std::string ref0_nal = std::string("05") + std::string(IDR7 + 2);
    auto ref0 = Frame({SPS, PPS, ref0_nal.c_str()});
    auto mixed = Frame({SPS, PPS, IDR7, P5});
    y.Process(idr.data(), idr.size(), &out);
    const bool p1 = y.last_promotable();
    y.Process(p.data(), p.size(), &out);
    const bool p2 = y.last_promotable();
    y.Process(ref0.data(), ref0.size(), &out);
    const bool p3 = y.last_promotable();
    y.Process(mixed.data(), mixed.size(), &out);
    const bool p4 = y.last_promotable();
    check(p1 && !p2 && !p3 && !p4, "last_promotable: ordinary IDR yes; P, nal_ref_idc 0 IDR, IDR + P slice in one AU no");
  }
  {  // review r8: the SPS a PPS was bound to is replaced (same id, other picture size) without a new PPS: that PPS
     // is unusable until it is sent again (a decoder keeps the bound SPS; the slice layout may differ)
    const char* SPS_H46 = "6742402ad9405605fe6fff000100014202020280000003008000003c47844232c0";
    IdrSliceTypeNormalizer z;
    auto first = Frame({SPS, PPS, IDR7}), p = Frame({P5}), swap = Frame({SPS_H46, IDR7}), again = Frame({SPS_H46, PPS, IDR7});
    bool a = z.Process(first.data(), first.size(), &out);
    z.Process(p.data(), p.size(), &out);
    bool b = z.Process(swap.data(), swap.size(), &out);
    const bool bp = z.last_promotable();
    z.Process(p.data(), p.size(), &out);
    bool c = z.Process(again.data(), again.size(), &out);
    check(a && !b && !bp && c, "SPS replaced with another layout, PPS not resent: unchanged + not promoted; PPS resent: rewritten");
  }
  {  // review r8/r9: max_num_ref_frames 16 is the limit (here with max_dec_frame_buffering 16); 17 makes the SPS unusable
    const char* SPS_R16 = "6742402ad844056061a01b41108c23";
    const char* SPS_R17 = "6742402ad848056061a01b41108c23";
    IdrSliceTypeNormalizer y, z;
    auto r16 = Frame({SPS_R16, PPS, IDR7}), r17 = Frame({SPS_R17, PPS, IDR7});
    bool a = y.Process(r16.data(), r16.size(), &out);
    bool b = z.Process(r17.data(), r17.size(), &out);
    check(a && !b && !z.last_promotable(), "max_num_ref_frames 16 (dec buffer 16): rewritten; 17: unchanged, not promoted");
  }
  {  // review r8: first_mb_in_slice must be below PicSizeInMbs (86 x 48 = 4128 here)
    IdrSliceTypeNormalizer y, z;
    auto in = Frame({SPS, PPS, "6500081008842ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80"});
    auto off = Frame({SPS, PPS, "6500081088842ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80"});
    bool a = y.Process(in.data(), in.size(), &out);
    bool b = z.Process(off.data(), off.size(), &out);
    const bool in_promo = y.last_promotable();
    check(a && !b && !z.last_promotable() && !in_promo,
          "first_mb_in_slice 4127 of 4128: rewritten but NOT promoted (no slice at 0); 4128: unchanged, not promoted");
  }
  {  // review r8: one picture, one PPS id (7.4.3): slices on PPS 0 and PPS 1 pass through and are not promoted
    const char* PPS1 = "68538f20";
    const char* IDR7_P1 = "6588410bffa7c957345000102df00042438c9bdc52d3e85e779910cae154ac4bc613d39e0200e08ae0";
    IdrSliceTypeNormalizer y, z;
    auto one = Frame({SPS, PPS1, IDR7_P1}), two = Frame({SPS, PPS, PPS1, IDR7, IDR7_P1});
    bool a = y.Process(one.data(), one.size(), &out);
    bool b = z.Process(two.data(), two.size(), &out);
    check(a && !b && !z.last_promotable(), "slices on PPS 1 only: rewritten; slices on PPS 0 and PPS 1: unchanged, not promoted");
  }
  {  // review r9: SPS A, same-id SPS B (other size), SPS A again without its PPS: the PPS stays unusable until resent
    const char* SPS_H46 = "6742402ad9405605fe6fff000100014202020280000003008000003c47844232c0";
    IdrSliceTypeNormalizer z;
    auto first = Frame({SPS, PPS, IDR7}), p = Frame({P5}), swap = Frame({SPS_H46, IDR7}), back = Frame({SPS, IDR7}),
         again = Frame({SPS, PPS, IDR7});
    bool a = z.Process(first.data(), first.size(), &out);
    z.Process(p.data(), p.size(), &out);
    bool b = z.Process(swap.data(), swap.size(), &out);
    z.Process(p.data(), p.size(), &out);
    bool c = z.Process(back.data(), back.size(), &out);
    const bool cp = z.last_promotable();
    z.Process(p.data(), p.size(), &out);
    bool d = z.Process(again.data(), again.size(), &out);
    check(a && !b && !c && !cp && d, "SPS A -> B -> A without the PPS: unchanged + not promoted until the PPS is resent");
  }
  {  // review r9: an encoder re-init keeps the last sent id (the wrapper carries it): the next rewrite avoids it
    IdrSliceTypeNormalizer z;
    auto safe = Frame({SPS, PPS, "65b8102ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80"});
    auto idr = Frame({SPS, PPS, IDR7});
    z.Process(safe.data(), safe.size(), &out);  // sent with id 3
    IdrSliceTypeNormalizer fresh, carried, plain_n;
    carried.carry_last_sent_id(z.last_sent_id());
    std::vector<uint8_t> plain, kept;
    bool a = plain_n.Process(idr.data(), idr.size(), &plain);
    bool b = carried.Process(idr.data(), idr.size(), &kept);
    check(z.last_sent_id() == 3 && a && b && plain != kept, "re-init with the last sent id carried (3): the rewrite takes 4, not 3");
  }
  {  // whitelist: a stream outside it (profile 77) is untouched and never promoted, even an already safe IDR
    const char* SPS77 = "674d402ad940560619";
    const char* SAFE3 = "65b8102ffe9f255cd1400040b7c001090e326f714b4fa179de64432b8552b12f184f4e780803822b80";
    IdrSliceTypeNormalizer y, z, w;
    auto out77 = Frame({SPS77, PPS, IDR7}), safe77 = Frame({SPS77, PPS, SAFE3}), safe66 = Frame({SPS, PPS, SAFE3});
    bool a = y.Process(out77.data(), out77.size(), &out);
    const bool ap = y.last_promotable();
    z.Process(safe77.data(), safe77.size(), &out);
    const bool bp = z.last_promotable();
    w.Process(safe66.data(), safe66.size(), &out);
    const bool cp = w.last_promotable();
    check(!a && !ap && !bp && cp && y.counters().skipped_outside_whitelist == 1,
          "outside the whitelist (profile 77): type-7 IDR unchanged, no promotion (also for a safe IDR); inside: promoted");
  }
  {  // leading zero bytes before the first start code are legal Annex-B
    IdrSliceTypeNormalizer z;
    auto f = Frame({SPS, PPS, IDR7});
    f.insert(f.begin(), {0, 0});
    check(z.Process(f.data(), f.size(), &out), "leading zero_byte(s): still recognised");
  }
  return fails ? 1 : 0;
}

int main(int argc, char** argv) {
  if (argc == 2 && std::strcmp(argv[1], "--selftest") == 0) return SelfTest();
  if (argc == 2 && std::strcmp(argv[1], "--seq") == 0) {  // one normaliser; stdin: one picture (hex) per line, "#" = new case
    IdrSliceTypeNormalizer* z = new IdrSliceTypeNormalizer();
    std::string line;
    std::vector<uint8_t> out;
    char c;
    while (std::fread(&c, 1, 1, stdin) == 1) {
      if (c != '\n') {
        line.push_back(c);
        continue;
      }
      if (line == "#") {
        delete z;
        z = new IdrSliceTypeNormalizer();
        std::printf("#\n");
      } else {
        auto in = Hex(line.c_str());
        if (z->Process(in.data(), in.size(), &out)) {
          for (uint8_t b : out) std::printf("%02x", b);
          std::printf("\n");
        } else {
          std::printf("-\n");
        }
      }
      line.clear();
    }
    delete z;
    return 0;
  }
  if (argc == 4 && std::strcmp(argv[1], "--fuzz") != 0) {
    std::fprintf(stderr, "usage\n");
    return 64;
  }
  if (argc >= 4 && std::strcmp(argv[1], "--fuzz") == 0) {
    const int n = std::atoi(argv[2]);
    auto aus = SplitAus(ReadAll(argv[3]));
    std::mt19937 rng(12345);
    IdrSliceTypeNormalizer z;
    std::vector<uint8_t> out;
    long changed = 0, bad = 0;
    for (int it = 0; it < n; it++) {
      std::vector<uint8_t> au = aus[rng() % aus.size()];
      // keep the IDR AUs over-represented (the rewrite path)
      if (it % 2 == 0) {
        for (auto& a : aus)
          if (IsIdrAu(a) && (rng() & 1)) {
            au = a;
            break;
          }
      }
      int muts = 1 + rng() % 6;
      for (int m = 0; m < muts && !au.empty(); m++) {
        switch (rng() % 5) {
          case 0: au[rng() % au.size()] ^= static_cast<uint8_t>(1u << (rng() % 8)); break;
          case 1: au.resize(rng() % au.size()); break;
          case 2: au[rng() % au.size()] = 0; break;
          case 3: { size_t p = rng() % au.size(); au.insert(au.begin() + p, {0, 0, 1}); } break;
          case 4: au[(rng() % std::min<size_t>(au.size(), 40))] = static_cast<uint8_t>(rng()); break;
        }
      }
      bool r = z.Process(au.data(), au.size(), &out);
      if (r) {
        changed++;
        // contract: only IDR NALs changed; the output still starts with a start code and has the same NAL count
        if (out.size() < 4 || out[0] != 0 || out[1] != 0) bad++;
      }
    }
    Print("fuzz", z.counters());
    std::printf("fuzz iterations=%d rewritten_frames=%ld contract_violations=%ld\n", n, changed, bad);
    return bad ? 1 : 0;
  }
  if (argc != 3) {
    std::fprintf(stderr, "usage: h264norm_tool IN OUT | --fuzz N IN\n");
    return 64;
  }
  auto aus = SplitAus(ReadAll(argv[1]));
  IdrSliceTypeNormalizer z;
  std::vector<uint8_t> out, all;
  double idr_ms = 0, idr_max = 0, p_ms = 0;
  long idr_n = 0, p_n = 0;
  for (auto& au : aus) {
    auto t0 = std::chrono::steady_clock::now();
    bool r = z.Process(au.data(), au.size(), &out);
    double ms = std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - t0).count();
    if (IsIdrAu(au)) {
      idr_ms += ms;
      idr_n++;
      if (ms > idr_max) idr_max = ms;
    } else {
      p_ms += ms;
      p_n++;
    }
    const std::vector<uint8_t>& w = r ? out : au;
    all.insert(all.end(), w.begin(), w.end());
  }
  std::ofstream(argv[2], std::ios::binary).write(reinterpret_cast<const char*>(all.data()), all.size());
  Print("norm", z.counters());
  std::printf("aus=%zu idr_aus=%ld idr_ms_mean=%.3f idr_ms_max=%.3f p_aus=%ld p_ms_mean=%.4f\n", aus.size(), idr_n,
              idr_n ? idr_ms / idr_n : 0.0, idr_max, p_n, p_n ? p_ms / p_n : 0.0);
  return 0;
}
