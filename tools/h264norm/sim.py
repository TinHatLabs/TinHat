# No-call model of an E2EE H.264 IDR through the sender's frame cryptor shape (libwebrtc frame_crypto_transformer.cc:
# unencrypted = first slice NALU payload_start + 2, AES-GCM over the rest, ciphertext||IV||trailer RBSP-escaped) and
# the receiver's depacketizer check (video_rtp_depacketizer_h264.cc ParseSliceHeader -> h264_sps_pps_tracker.cc:
# an IDR whose pps_id is not a PPS it has seen = frame dropped + key frame request). Usage: sim.py FILE [UNENC_EXTRA]
import sys, os, random
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
sys.path.insert(0, os.path.dirname(__file__))
from slicebits import nalus, unescape, BR  # noqa
def escape(p):
    o=bytearray(); z=0
    for x in p:
        if z>=2 and x<=3: o.append(3); z=0
        o.append(x); z = z+1 if x==0 else 0
    return bytes(o)
def parse_pps(nal_payload):
    r=BR(unescape(nal_payload)+b"\x00"*8)
    try:
        r.ue(); r.ue(); return r.ue()
    except Exception: return None
f=sys.argv[1]; extra=int(sys.argv[2]) if len(sys.argv)>2 else 0
trials=int(os.environ.get("TRIALS","2000"))
b=open(f,"rb").read()
idr=[n for n in nalus(b) if n[0]&0x1f==5]
p=[n for n in nalus(b) if n[0]&0x1f==1][:50]
rnd=random.Random(7)
def run(nals):
    bad=0; tot=0
    for nal in nals:
        for _ in range(trials // max(1,len(nals))):
            key=rnd.randbytes(16); iv=rnd.randbytes(12)
            ue=2+extra  # NAL header + 1 byte (+ the plant's extra)
            head, rest = nal[:ue], nal[ue:]
            ct=AESGCM(key).encrypt(iv, bytes(rest), None)
            frame = head + escape(ct + iv + bytes([12, 0]))
            pps=parse_pps(frame[1:])
            tot+=1; bad += (pps != 0)
    return bad, tot
for name, nals in (("IDR", idr), ("P", p)):
    bad, tot = run(nals)
    print(f"{f.split('/')[-1]} extra={extra} {name}: {bad}/{tot} rejected by the receiver's PPS check ({100*bad/max(1,tot):.1f} %)")
# control: the same IDRs rewritten to OpenH264's header shape (slice_type 2 instead of 7: pps_id ends at bit 5)
def to_st2(nal):
    from slicebits import BR as _BR
    raw=unescape(nal[1:]); r=_BR(raw+b"\x00"*4); fm=r.ue(); st=r.ue(); pps=r.ue(); pos=r.p
    bits="".join(str((raw[i>>3]>>(7-(i&7)))&1) for i in range(len(raw)*8))
    nb="1"+"011"+"1"+bits[pos:]
    nb+= "0"*((8-len(nb)%8)%8)
    return bytes([nal[0]]) + escape(bytes(int(nb[i:i+8],2) for i in range(0,len(nb),8)))
if os.environ.get("ST2"):
    bad, tot = run([to_st2(n) for n in idr])
    print(f"control slice_type 2 (OpenH264 shape) IDR: {bad}/{tot} rejected ({100*bad/max(1,tot):.1f} %)")
