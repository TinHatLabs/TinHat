import sys
def nalus(b):
    i=0; n=len(b); starts=[]
    while i < n-3:
        if b[i]==0 and b[i+1]==0 and b[i+2]==1:
            starts.append(i+3); i+=3
        else: i+=1
    for k,s in enumerate(starts):
        e = starts[k+1]-3 if k+1 < len(starts) else n
        while e> s and b[e-1]==0: e-=1
        yield b[s:e]
def unescape(p):
    o=bytearray(); z=0
    for x in p:
        if z>=2 and x==3: z=0; continue
        o.append(x); z = z+1 if x==0 else 0
    return bytes(o)
class BR:
    def __init__(s,d): s.d=d; s.p=0
    def bit(s):
        v=(s.d[s.p>>3]>>(7-(s.p&7)))&1; s.p+=1; return v
    def ue(s):
        z=0
        while s.bit()==0: z+=1
        v=0
        for _ in range(z): v=(v<<1)|s.bit()
        return (1<<z)-1+v
from collections import Counter
def main():
  for f in sys.argv[1:]:
      b=open(f,"rb").read(); c=Counter(); ex={}
      for nal in nalus(b):
          t=nal[0]&0x1f
          if t not in (1,5): continue
          r=BR(unescape(nal[1:]))
          fm=r.ue(); st=r.ue(); pos_st=r.p; pps=r.ue(); pos_pps=r.p
          key=(t,st,pps,pos_pps)
          c[key]+=1
          ex.setdefault(key, nal[1:3].hex())
      print(f.split("/")[-1])
      for k,v in sorted(c.items()):
          t,st,pps,endbit=k
          print(f"  nal={t} slice_type={st} pps_id={pps} pps_id ends at bit {endbit} of the slice header (plaintext = first 8 bits) n={v} first2={ex[k]}")

if __name__ == '__main__':
    main()