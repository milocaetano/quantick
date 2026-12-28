set -u
BASE=a8e2372a5a10e43c2a803a747801f60b3c008e2d
HEADSHA=360b0ab7c07e35001566e3f4199c28df6a59f497
SRC="crates/broker-mt5/src crates/paper/src crates/trading/src"
git diff --stat $HEADSHA HEAD -- crates
C="cargo test --config tools/ci/test-profile.toml -p quantick-paper --test close_line"
build() { $C --no-run >"$1.log" 2>&1 || { grep -E '^error' -A14 "$1.log" | head -250; exit 1; }; cp "$(grep -oE 'target/debug/deps/close_line-[0-9a-f]+' "$1.log" | tail -1)" "/tmp/$1"; }
build new
git checkout -q $BASE -- $SRC; git diff --stat HEAD -- $SRC | tail -1
touch crates/{broker-mt5,paper,trading}/src/lib.rs
build old
git checkout -q HEAD -- $SRC
cmp /tmp/old /tmp/new && { echo same; exit 1; }
echo "=== NAMED"; TREE=new /tmp/new named --nocapture 2>&1 | grep -vE '^test |^running'
go() { # name account from count
  for t in old new; do TREE=$t ACCOUNT=$2 FROM=$3 COUNT=$4 HASHES=/tmp/$1.$t timeout 1500 /tmp/$t sessions --nocapture >/tmp/$1.$t.out 2>&1; echo "$1 $t exit $? at $(date +%T)"; done
  sort -n /tmp/$1.old >/tmp/a; sort -n /tmp/$1.new >/tmp/b
  echo "$1 compared $(wc -l </tmp/a) $(wc -l </tmp/b), sent or said differs: $(paste -d' ' /tmp/a /tmp/b | awk '$2!=$5' | wc -l), toasts differ: $(paste -d' ' /tmp/a /tmp/b | awk '$3!=$6' | wc -l)"
  for s in $(paste -d' ' /tmp/a /tmp/b | awk '$2!=$5{print $1}' | head -4) $(paste -d' ' /tmp/a /tmp/b | awk '$3!=$6{print $1}' | head -4); do
    for t in old new; do TREE=$t ACCOUNT=$2 DUMP=$s HASHES=x /tmp/$t sessions --nocapture 2>&1 | grep -vE '^  (LINE|!!)' >/tmp/d.$t; done
    echo "--- diff of $s"; diff -U 12 /tmp/d.old /tmp/d.new | cut -c1-300 | head -60
  done
  grep -E 'panicked|test result' /tmp/$1.*.out | head; cat /tmp/$1.new.out | grep -vE '^test |^running'
}
S=$(date +%s); go warm 0 9000000 4000; E=$(( $(date +%s) - S )); echo "4000 took $E s"
echo "=== VENUE"; go venue 0 0 ${VENUE:-160000}
echo "=== ACCOUNT"; go account 1 0 ${ACCOUNTS:-40000}
