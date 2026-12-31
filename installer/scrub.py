# Same-length replacement of the Windows user folder in build paths. usage: scrub.py in.exe out.exe
import sys,re,os
u=os.environ['USERNAME'].encode(); assert len(u)>=3
b=open(sys.argv[1],'rb').read(); r=(b'build'+b'_'*len(u))[:len(u)]
n,c=re.subn(rb'(?i)(Users[\\/]+)'+re.escape(u),lambda m:m.group(1)+r,b)
w=u.decode().encode('utf-16le'); c2=n.count(w); n=n.replace(w,r.decode().encode('utf-16le'))
assert len(n)==len(b)
left=len(re.findall(rb'(?i)(?<![a-z])'+re.escape(u)+rb'(?![a-z])',n)); print('replaced',c,'+',c2,'utf16; left',left)
open(sys.argv[2],'wb').write(n); sys.exit(bool(left))
