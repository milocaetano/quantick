# The tests on this tree, then on the sources of e14cb64ba, and what got worse.
run() { cargo test --config tools/ci/test-profile.toml -p quantick-broker-mt5 --test flat_proof -- --nocapture --test-threads=4 >"$1.txt" 2>&1; echo "$1 exit $?"; }
show() {
  echo "===== $1"
  grep -E '^error|^test |^RESULT|panicked' -A4 "$1.txt" | grep -E 'error|-->|^test |^RESULT|panicked|assert|left|right' | cut -c1-400 | head -80
  grep -E '^WAIT' "$1.txt"
  grep -E '^PROBE (flat|restart)' "$1.txt" | cut -c1-500
  grep -E '^COUNT' "$1.txt" | sed -E 's/^COUNT [0-9] //' | awk -F': ' '{n[$1]+=$2} END{for(k in n) print "TOTAL "k": "n[k]}' | sort
  grep '^FOUND' "$1.txt" | awk '{c=$3; sub(/x/,"",c); $1=$2=$3=""; n[$0]+=c} END{for(k in n) print "ALLFOUND "n[k]" "k}' | sort
  grep -oE 'ACK side .*' "$1.txt" | sed -E 's/side -?1, //' | sort | uniq -c
  grep -E '^TRACE (439|990|113980) ' "$1.txt"
}
export SESSIONS=20000 SEEDS=439,990,1008,2262,4432,39511,77425,77701
run new; show new
git checkout -q e14cb64ba -- crates/broker-mt5/src crates/paper/src crates/trading/src
export OLD=1
run old; show old
git checkout -q HEAD -- crates
python3 crates/broker-mt5/tests/s10c/compare.py; red=$?
echo "===== presses, before and after"
grep '^HAND' new.txt | sort >n.txt; grep '^HAND' old.txt | sort >o.txt
wc -l n.txt o.txt
python3 - <<'P'
import re,collections
def load(p):
    out={}
    for l in open(p,encoding='utf-8'):
        k,v=l.split(': at once ',1); k=re.sub(r' \(order resting .*','',k); out[k]=v.strip()
        out[k]=(l.split('(order resting ')[1].split(')')[0],)+tuple(re.split(r'; said |; later |; ends ',v.strip()))
    return out
n,o=load('n.txt'),load('o.txt')
c=collections.Counter(); shown=collections.Counter()
for k in sorted(o):
    a,b=o[k],n.get(k)
    if a==b: c['the same']+=1; continue
    which=[w for w,x,y in zip(('resting','at once','said','later','ends'),a,b) if x!=y]
    key=(k.split(' locked ')[1].split()[0],)+tuple(which); c[key]+=1; shown[key]+=1
    if shown[key]<=4 or 'at once' in which and a[0]==b[0]: print('DIFF',k,'\n   before',a,'\n   after ',b)
for k,v in c.items(): print('PRESSES',k,v)
P
grep -q '^error\|panicked' new.txt old.txt && red=1
exit $red
