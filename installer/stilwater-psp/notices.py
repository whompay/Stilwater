# setup189: third-party notices of the PSP setup. usage (repo root): notices.py out.txt < cargo tree lines of psp-pack ('{p}|{l}')
import sys,re,os,glob
R1=glob.glob('stilwater/.cargo-home/registry/src/*/')[0]; R2=glob.glob('stilwater-psp/.toolchain/cargo/registry/src/*/')[0]
rows=[]
for l in sys.stdin:
    p,_,lic=l.strip().replace(' (*)','').partition('|'); m=re.match(r'(\S+) v(\S+)',p)
    if m and '(C:' not in p and '(file' not in p and '(proc-macro)' not in p: rows.append((m[1],m[2],lic,R1+f'{m[1]}-{m[2]}'))
for n,v in (('adler2','2.0.1'),('bitflags','2.13.2'),('bytemuck','1.25.2'),('glam','0.30.10'),('miniz_oxide','0.9.1'),('num_enum','0.7.6'),('paste','1.0.15')):
    d=R2+f'{n}-{v}'; rows.append((n,v,re.search(r'(?m)^license = "(.*)"',open(d+'/Cargo.toml',encoding='utf8').read())[1],d))
for n in ('libm','psp'):
    d='stilwater-psp/vendor/'+n; t=open(d+'/Cargo.toml',encoding='utf8').read(); rows.append((n,re.search(r'(?m)^version = "(.*?)"',t)[1]+' (changed for this port)',re.search(r'(?m)^license = "(.*?)"',t)[1],d))
rows=sorted(set(rows))
out=["THIRD-PARTY SOFTWARE IN STILWATER PSP","","Stilwater is a fan project, not affiliated with or endorsed by Volition, THQ Nordic, Deep Silver, Plaion, Sony or Microsoft.","Setup contains no game artwork, sound or video; those are made from your own disc.","",
"FFmpeg (libavcodec, libavutil 4.4; WMA, XMA and Bink decoders) is free software under the GNU LGPL 2.1 or later. Its licence is at the","end. Only Setup uses it (stilwater-ffmpeg.dll, unpacked beside psp-pack.exe while Setup works). You may replace it: its source, build","instructions and how to run psp-pack.exe with your own build are in stilwater-psp-ffmpeg-source.zip, published with Setup.","Source: https://github.com/wmarti/FFmpeg commit 0604b464c7cb4ebc94940cf1f324a3b26b87717c.","",
"Visual C++ runtime (vcruntime140.dll), Copyright (c) Microsoft Corporation.","","Rust libraries (Setup's converter and the PSP program):",""]
texts={}; miss=[]
for n,v,l,d in rows:
    out.append(f'  {n} {v}   {l}')
    fs=[f for f in sorted(glob.glob(d+'/**/*',recursive=True)) if os.path.isfile(f) and re.match(r'(?i)(licen[sc]e|copying|notice|copyright|unlicense)',os.path.basename(f)) and not f.endswith('.rs')]
    if not fs: miss.append(f'{n} {v} ({l})')
    for f in fs: texts.setdefault(open(f,encoding='utf8',errors='replace').read().replace('\r\n','\n').strip(),[]).append(f'{n} {v}')
for t,n in texts.items(): out+=['','='*100,'Used by: '+', '.join(dict.fromkeys(n)),'',t]
out+=['','='*100,'FFmpeg: GNU LGPL 2.1','',open('tools/rexglue-sdk/thirdparty/FFmpeg/COPYING.LGPLv2.1',encoding='utf8').read().strip()]
if miss: out+=['','='*100,'These packages name their licence but ship no licence file:','']+['  '+m for m in miss]
open(sys.argv[1],'w',encoding='utf8',newline='\r\n').write('\n'.join(out)+'\n'); print(len(rows),'packages',len(texts),'texts; no file:',miss)
