set -u
BASE=a8e2372a5a10e43c2a803a747801f60b3c008e2d
HEADSHA=4fd99fa46bb8dcb1f223f5600e89439639f656c6
TIP=adf73fcc1486bb6a9fa7ebdd3897264567ab88a8
SRC="crates/broker-mt5/src crates/paper/src crates/trading/src"
git diff --stat $HEADSHA HEAD -- crates
C="cargo test --config tools/ci/test-profile.toml -p quantick-paper --test close_line"
build() { $C --no-run >"$1.log" 2>&1 || { grep -E '^error' -A14 "$1.log" | head -250; exit 1; }; cp "$(grep -oE 'target/debug/deps/close_line-[0-9a-f]+' "$1.log" | tail -1)" "/tmp/$1"; }
build new
git checkout -q $BASE -- $SRC; git diff --stat HEAD -- $SRC | tail -1
touch crates/{broker-mt5,paper,trading}/src/lib.rs
build old
git checkout -q $TIP -- $SRC; touch crates/{broker-mt5,paper,trading}/src/lib.rs; build tip
git checkout -q HEAD -- $SRC
cmp /tmp/old /tmp/new && { echo same; exit 1; }
for x in new tip; do echo "=== NAMED $x"; TREE=new /tmp/$x named --nocapture 2>&1 | grep -vE '^test |^running'; done
one() { # tree what account from count
  T=new; [ $1 = old ] && T=old
  TREE=$T ACCOUNT=$3 FROM=$4 COUNT=$5 HASHES=/tmp/$2.$1 timeout 1500 /tmp/$1 sessions --nocapture >/tmp/$2.$1.out 2>&1; echo "$1 $2 exit $? at $(date +%T)"
  sort -n -o /tmp/$2.$1 /tmp/$2.$1; }
go() { # what account from count
  for x in old new tip; do one $x "$@"; done
  for x in new tip; do
    paste -d' ' /tmp/$1.old /tmp/$1.$x >/tmp/p
    echo "$1 $x: compared $(awk '$1==$4' /tmp/p | wc -l), sent or said differs: $(awk '$2!=$5' /tmp/p | wc -l), toasts differ: $(awk '$3!=$6' /tmp/p | wc -l)"
    for s in $(awk '$2!=$5{print $1}' /tmp/p | head -4) $(awk '$3!=$6{print $1}' /tmp/p | head -4); do
      TREE=old ACCOUNT=$2 DUMP=$s /tmp/old sessions --nocapture 2>&1 | grep -vE '^  (LINE|!!)' >/tmp/d.old
      TREE=new ACCOUNT=$2 DUMP=$s /tmp/$x sessions --nocapture 2>&1 | grep -vE '^  (LINE|!!)' >/tmp/d.new
      echo "--- diff of $s"; diff -U 3 /tmp/d.old /tmp/d.new | cut -c1-420 | head -40
    done
    echo "=== RESULT $1 $x"; grep -E 'panicked|test result' /tmp/$1.old.out /tmp/$1.$x.out | head; grep -vE '^test |^running' /tmp/$1.$x.out
  done
}
echo "=== VENUE"; go venue 0 1000000 ${VENUE:-300000}
echo "=== ACCOUNT"; go account 1 1000000 ${ACCOUNTS:-120000}
