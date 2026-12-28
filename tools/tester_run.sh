set -u
export RUSTFLAGS="-Awarnings"
O=/tmp/out; mkdir -p $O
T='--test leftover --test reduce_diff'
git worktree add -q ../base 3afe85b1f0826a4f93a01d817b91102aa57a7f9a
cp -r crates/broker-mt5/tests/. ../base/crates/broker-mt5/tests/
cp crates/broker-mt5/Cargo.toml ../base/crates/broker-mt5/Cargo.toml
cp crates/paper/tests/{gap_diff,edit_diff}.rs ../base/crates/paper/tests/
rc=0
for side in new old; do
  [ $side = new ] && cd "$GITHUB_WORKSPACE" || cd "$GITHUB_WORKSPACE/../base"
  export CARGO_TARGET_DIR=$PWD/target
  cargo test -p quantick-broker-mt5 $T --no-run 2>&1 | grep -E "^(error|warning: unused)|-->|Executable|Finished|^ +\|" | head -60
  [ ${PIPESTATUS[0]} = 0 ] || { echo "BUILD FAILED $side"; for t in leftover reduce_diff; do cargo test -p quantick-broker-mt5 --test $t --no-run 2>&1 | grep -A9 ^error | head -80; done; }
  echo "######## $side: quiet"
  QUIET_TRACE=$O/quiet.$side RUNS=15000 cargo test -q -p quantick-broker-mt5 --test leftover quiet_trace -- --nocapture 2>&1 | tail -5
  echo "######## $side: gate"
  RUNS=30000 cargo test -q -p quantick-broker-mt5 --test leftover gate -- --nocapture 2>&1 | cut -c1-900 | tail -400
  for n in 1 2; do NOLOCK=$n TRACE=$O/mt5.$n.$side RUNS=15000 SEED=200000 cargo test -q -p quantick-broker-mt5 --test reduce_diff -- --nocapture >/dev/null 2>&1 || echo "mt5 trace failed"; done
  for c in "0 0" "2 0" "1 0" "0 1" "0 2" "2 1"; do set -- $c
    echo "######## $side: real adapter, blind $1 rules $2"
    BLIND=$1 RULES=$2 RUNS=30000 SEED=300000 cargo test -q -p quantick-broker-mt5 --test reduce_diff -- --nocapture 2>&1 | cut -c1-700 | tail -150
  done
  echo "######## $side: gaps and edits"
  TRACE=$O/edit.$side cargo test -q -p quantick-paper --test gap_diff --test edit_diff -- --nocapture 2>&1 | cut -c1-700 | tail -40
done
echo "######## new: the gate's own properties, many cases"
cd "$GITHUB_WORKSPACE"; export CARGO_TARGET_DIR=$PWD/target
PROPTEST_CASES=30000 cargo test -q -p quantick-paper --test order_gate_properties 2>&1 | tail -30
echo "######## new: paper, sim and adapter tests"
cargo test -q -p quantick-paper -p quantick-sim -p quantick-trading 2>&1 | grep -E "test result|FAILED|failed|panicked" | head -40
echo "######## old: the pull request's own tests on main"
cp crates/paper/src/account/{reducing_tests,lock_stop_edit_tests,order_locks_tests,lock_tests}.rs ../base/crates/paper/src/account/
cp crates/paper/tests/order_gate_properties.rs ../base/crates/paper/tests/
cd ../base; export CARGO_TARGET_DIR=$PWD/target
sed -i 's/READS_AFTER_DOUBT/3_u64/' crates/paper/src/account/reducing_tests.rs
cargo test -q -p quantick-paper --lib -- account:: 2>&1 | grep -E "^error|-->|test result|^    account" | sort -u | head -60
cargo test -q -p quantick-paper --test order_gate_properties 2>&1 | grep -E "^error|test result|^    a_" | head
cd $O
echo "######## compare"
wc -l *; sha256sum quiet.* mt5.*
for t in quiet mt5.1 mt5.2; do cmp $t.new $t.old && echo "$t SAME" || { echo "$t DIFFERS"; diff $t.old $t.new | head -20 | cut -c1-1500; }; done
python3 - <<'P'
a=open('edit.old').read().split('\n');b=open('edit.new').read().split('\n')
from collections import Counter,defaultdict
c=Counter();ex=defaultdict(list)
for x,y in zip(a,b):
    if x!=y:
        X=x.split('|');Y=y.split('|')
        k=(X[1].split()[1],X[-2],'->',Y[-2]);c[k]+=1
        if len(ex[k])<6: ex[k].append(x+'\n     '+y)
print(len(a),len(b),'lines');
for k,n in c.most_common(): print(n,k); print('   '+'\n   '.join(ex[k]))
P
exit 0
