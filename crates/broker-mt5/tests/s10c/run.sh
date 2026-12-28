export SESSIONS=20000
cargo test --config tools/ci/test-profile.toml -p quantick-broker-mt5 --test flat_proof -- --nocapture --test-threads=4 >new.txt 2>&1; echo "exit $?"
grep -E '^error|panicked' -A9 new.txt | head -80
for w in SAID SILENT; do for f in seed acknowledged unseen "too late" over around twice hidden; do echo "$w $f: $(grep -c "^$w $f" new.txt)"; done; done
echo "silent and watched:"
grep '^SILENT seed' new.txt | grep -v 'another login' | grep -vE 'list wrong 2.*(logged|link back|log-in)' >s.txt; wc -l s.txt
awk '{print length($0)" "$0}' s.txt | sort -n | cut -d' ' -f2- | head -25
for f in acknowledged unseen "too late" over around twice hidden; do echo "== $f"; grep "^SILENT $f" new.txt | awk '{print length($0)" "$0}' | sort -n | cut -d' ' -f2- | head -8; done
