# The tree before the change becomes a process that answers scripts; the tests of this tree ask it.
set -u
BASE=a8e2372a5a10e43c2a803a747801f60b3c008e2d
C="cargo test --config tools/ci/test-profile.toml -p quantick-broker-mt5 --test close_waits"
T=crates/broker-mt5/tests/close_waits.rs
build() { $C --no-run >"$1.log" 2>&1 || { grep -E '^error' -A12 "$1.log" | head -200; exit 1; }; cp "$(grep -oE 'target/debug/deps/close_waits-[0-9a-f]+' "$1.log" | tail -1)" "/tmp/$1"; }
if [ -z "${CHECK:-}" ]; then
  git diff --stat $BASE origin/main -- crates/broker-mt5 crates/paper crates/trading
  cp $T /tmp/t.rs
  git checkout -q $BASE -- crates/broker-mt5/src crates/paper/src crates/trading/src
  sed -i -e 's/^const NEW: bool = true;.*/const NEW: bool = false;/' -e 's/^fn on_panel.*/fn on_panel(_: \&PaperAccount, _: bool) -> Option<String> { None }/' $T
  build old
  git checkout -q HEAD -- crates/broker-mt5/src crates/paper/src crates/trading/src; cp /tmp/t.rs $T
fi
git diff --stat HEAD -- crates | tail -3
find crates -name '*.rs' -newer /tmp/old -path '*src*' -exec touch {} + 2>/dev/null; touch crates/{broker-mt5,paper,trading}/src/lib.rs $T
build new
cmp /tmp/old /tmp/new && { echo "both the same"; exit 1; }
export OLD_BIN=/tmp/old
/tmp/new --nocapture --test-threads=4 >out.txt 2>&1; echo "exit $?"
grep -E '^test |test result|panicked' out.txt | tail -30
echo "=========== SUMMARY"; grep -E '^(SESSIONS|COUNT|KIND) ' out.txt | sort
echo "=========== NAMED"; sed -n '/^NAMED/,/^test /p' out.txt | cut -c1-600
echo "=========== EXAMPLES"; grep -vE '^(SESSIONS|COUNT|KIND) |^NAMED|own exposure at the broker at|sent: watch|--- acknowledge$' out.txt | cut -c1-330 | head -45000

