# The tests on this tree, then on the sources of e14cb64ba, and what differs.
run() { cargo test --config tools/ci/test-profile.toml -p quantick-broker-mt5 --test flat_proof -- --nocapture --test-threads=4 >"$1.txt" 2>&1; echo "$1 exit $?"; }
show() {
  echo "===== $1"
  grep -E '^(error|warning: unused)|^test |^RESULT|panicked' -A4 "$1.txt" | grep -v '^--' | cut -c1-400 | head -120
  grep -E '^WAIT' "$1.txt"
  grep '^FOUND' -A1 "$1.txt" | cut -c1-2500
  grep -E '^PROBE (flat|restart)' "$1.txt" | cut -c1-700
  grep -E '^COUNT|^RESULT random' "$1.txt" | sed -E 's/^COUNT [0-9] //' | awk -F': ' '{n[$1]+=$2} END{for(k in n) print "TOTAL "k": "n[k]}' | sort
  grep '^FOUND' "$1.txt" | awk '{c=$3; sub(/x/,"",c); $1=$2=$3=""; n[$0]+=c} END{for(k in n) print "ALLFOUND "n[k]" "k}' | sort
  grep -oE 'ACK side .*' "$1.txt"
  grep -oE 'EVERY .*' "$1.txt" | head -25 | cut -c1-1200
  grep -E '^PROBE (after|flatten)' "$1.txt" | sed -E 's/side -?1|(for|wrong) [0-9]+//g' | cut -c1-200 | sort | uniq -c | sort -rn | head -40
  grep '^FAIL' "$1.txt" | sed -E 's/side -?1, |, both (true|false)|[0-9]+ (cancels|left)|, [A-Z][a-z]+, locked first (true|false)//g; s/(block|\[).*//; s/ for [0-9]+//; s/rests.*/rests/;s/told.*/told/' | sort | uniq -c
  echo "FAIL lines: $(grep -c '^FAIL' "$1.txt")"
  grep '^FAIL' "$1.txt" | cut -c1-900 | awk '{k=$2" "$3; if (n[k]++ < 3) print}' | head -40
}
export SESSIONS=${SESSIONS:-20000}
run new; show new
git checkout -q e14cb64ba -- crates/broker-mt5/src crates/paper/src crates/trading/src
export OLD=1 SESSIONS=20000
run old; show old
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
git checkout -q HEAD -- crates
! grep -q '^FAIL\|^FOUND\|^error\|panicked' new.txt
