#!/bin/bash
# `vyrn build --quick` on this machine: each example against what it is recorded to print,
# then the native suites with every native build made quick. Run from the repository root.
# An example fails unless it stands in `other`, whose output no two runs share.
set -u
root=$PWD
other=" clock empty_path files fonts gentable listdir mandelbrot "
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_LTO=off
(cd compiler && cargo build --quiet --release -p vyrn-cli) || exit 1
real=$root/compiler/target/release/vyrn
export real root out=${RUNNER_TEMP:-/tmp}/quick VYRN_GEN_CACHE_DIR=${RUNNER_TEMP:-/tmp}/gen
mkdir -p "$out/run"
ln -sfn "$root/examples" "$out/run/examples"
ln -sfn "$root/std" "$out/run/std"
one() {
  n=$1 o=$out/$1
  "$real" build --quick "$root/examples/$n.vyrn" -o "$o" > "$o.log" 2>&1 || {
    # A program the compiler refuses is recorded to end with 1.
    [ -f "$root/examples/expected/$n.stdout" ] && [ "$(cat "$root/examples/expected/$n.exit" 2> /dev/null || echo 0)" = 0 ] \
      && echo "no build: $n: $(head -c 300 "$o.log" | tr '\n' ' ')"
    return
  }
  i=/dev/null a=()
  [ -f "$root/examples/$n.stdin" ] && i=$root/examples/$n.stdin
  if [ -f "$root/examples/$n.args" ]; then while IFS= read -r l; do a+=("$l"); done < "$root/examples/$n.args"; fi
  cd "$out/run" && [ "$n" = processes ] && cd "$root/examples"
  "$o" ${a[@]+"${a[@]}"} < "$i" > "$o.out" 2> "$o.err"
  x=$? e=$root/examples/expected/$n
  if [ "$x" = "$(cat "$e.exit" 2> /dev/null || echo 0)" ] && cmp -s "$o.out" "$e.stdout" && cmp -s "$o.err" "$e.stderr"; then
    echo ok
  else
    echo "differs: $n: exit $x: $(head -c 200 "$o.err" | tr '\n' ' ')"
  fi
  rm -f "$o"
}
export -f one
start=$SECONDS
ls examples/*.vyrn | xargs -n1 basename | sed 's/\.vyrn$//' | xargs -P4 -I{} bash -c 'one {}' | sort | uniq -c > "$out/all"
cat "$out/all"
echo "examples: $((SECONDS - start)) s"
bad=0
grep -E "differs:|no build:" "$out/all" | while read -r _ a b rest; do
  n=${b%:}; [ "$a" = no ] && n=${rest%%:*}
  case $other in *" $n "*) ;; *) echo "$n" ;; esac
done > "$out/bad"
if [ -s "$out/bad" ]; then echo "failed examples: $(tr '\n' ' ' < "$out/bad")"; bad=1; fi
grep -q "ok$" "$out/all" || bad=1

# A page over TLS, by the roots the host holds.
sed 's#https://127.0.0.1:1#https://example.com#' compiler/vyrn-cli/tests/fetch/tls.vyrn > "$out/tls.vyrn"
"$real" build --quick "$out/tls.vyrn" -o "$out/tls" && "$out/tls" | head -c 60 | tee "$out/tls.out"
echo
grep -q "^body: " "$out/tls.out" || { echo "failed: a page over TLS"; bad=1; }

# The suites find `vyrn` at a fixed path, so a script stands there and adds the flag.
cd compiler
"$real" update --locked > /dev/null 2>&1 || true
tests=$(cargo test --release -p vyrn-cli --test all --no-run 2>&1 | sed -n 's/.*(\(.*\))$/\1/p' | tail -1)
mv "$real" "$real.real"
cat > "$real" <<'S'
#!/bin/bash
if [ "$1" = build ] && [[ " $* " != *" --target "* ]]; then shift; exec "$0.real" build --quick "$@"; fi
exec "$0.real" "$@"
S
chmod +x "$real"
case $tests in /*) ;; *) tests=$PWD/$tests ;; esac
# The one left out trusts a root of its own, which takes clang and wabt.
(cd vyrn-cli && "$tests" --skip a_native_https_request_answers_as_the_engine_does fetch:: serve:: process:: clib:: parallel:: waits:: net:: allocators:: boundaries:: memory:: traps::) || bad=1
mv -f "$real.real" "$real"
exit $bad
