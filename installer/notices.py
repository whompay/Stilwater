# Writes the third-party notices for the exe. usage (from stilwater/): notices.py out.txt < "cargo tree" lines '{p}|{l}'
import sys,re,os,glob
root=glob.glob('.cargo-home/registry/src/*/')[0]
rows=sorted({l.strip().replace(' (*)','') for l in sys.stdin if '|' in l})
out=["THIRD-PARTY SOFTWARE IN STILWATER","","Stilwater is a fan project, not affiliated with or endorsed by Volition, THQ Nordic, Deep Silver, Plaion or Microsoft.","It contains no game files; those come from your own copies.","",
"Motion data: the basketball clips were made from the CMU Graphics Lab Motion Capture Database, mocap.cs.cmu.edu,","created with funding from NSF EIA-0196217.","",
"FFmpeg (libavcodec, libavutil 4.4; WMA / XMA decoder) is free software under the GNU LGPL 2.1 or later. Its licence is at the end.","It is the file Engine\\stilwater-ffmpeg.dll, which you may replace with your own build. How to build it: see","stilwater-ffmpeg-source.zip, published with Stilwater.","Source: https://github.com/wmarti/FFmpeg commit 0604b464c7cb4ebc94940cf1f324a3b26b87717c.","",
"DirectX Shader Compiler (dxcompiler.dll, dxil.dll) and Visual C++ runtime (vcruntime140.dll), Copyright (c) Microsoft Corporation.","","Rust libraries:",""]
texts={}; miss=[]
for r in rows:
    p,l=r.split('|',1); m=re.match(r'(\S+) v(\S+)',p)
    if not m or '(C:' in p or '(file' in p: continue
    d=os.path.join(root,f'{m[1]}-{m[2]}'); out.append(f'  {m[1]} {m[2]}   {l}')
    fs=[f for f in sorted(glob.glob(d+'/**/*',recursive=True)) if os.path.isfile(f) and re.match(r'(?i)(licen[sc]e|copying|notice|copyright|unlicense)',os.path.basename(f)) and not f.endswith('.rs')]
    if not fs: miss.append(f'{m[1]} {m[2]} ({l})')
    for f in fs:
        t=open(f,encoding='utf8',errors='replace').read().replace('\r\n','\n').strip(); texts.setdefault(t,[]).append(f'{m[1]} {m[2]}')
for t,n in texts.items(): out+=['','='*100,'Used by: '+', '.join(dict.fromkeys(n)),'',t]
lua=open(glob.glob(root+'lua-src-*/lua-5.1*/lua.h')[0],encoding='latin1').read(); i=lua.index('* Copyright (C)'); out+=['','='*100,'Lua 5.1','',re.sub(r'(?m)^\* ?','',lua[i:lua.index('****',i)]).strip()]
for name,f in (('FFmpeg: GNU LGPL 2.1','../tools/rexglue-sdk/thirdparty/FFmpeg/COPYING.LGPLv2.1'),):
    if f: out+=['','='*100,name,'',open(f,encoding='utf8',errors='replace').read().strip()]
if miss: out+=['','='*100,'These packages name their licence but ship no licence file:','']+['  '+m for m in miss]
open(sys.argv[1],'w',encoding='utf8',newline='\r\n').write('\n'.join(out)+'\n')
print(len(rows),'packages',len(texts),'texts; no file:',miss)
