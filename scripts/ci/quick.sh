#!/bin/bash
# `vyrn build --quick` on this machine: each example against what it is recorded to print,
# then the native suites with every native build made quick. Run from the repository root.
# An example fails unless it stands in `other`, whose output no two runs share.
set -u
root=$PWD
other=" clock empty_path files fonts gentable listdir mandelbrot "
export CARGO_INCREMENTAL=0 CARGO_PROFILE_RELEASE_LTO=off
(cd compiler && cargo build --quiet --release -p vyrn-cli) || exit 1
# On Windows a program's name ends with `.exe`, and the paths are those of its bash.
x=
if [ "${OS:-}" = Windows_NT ]; then
  x=.exe
  RUNNER_TEMP=$(cygpath -u "$RUNNER_TEMP")
fi
real=$root/compiler/target/release/vyrn$x
export x real root out=${RUNNER_TEMP:-/tmp}/quick VYRN_GEN_CACHE_DIR=${RUNNER_TEMP:-/tmp}/gen
mkdir -p "$out/run"
if [ -n "$x" ]; then
  cp -R examples std "$out/run/"
else
  ln -sfn "$root/examples" "$out/run/examples"
  ln -sfn "$root/std" "$out/run/std"
fi
# The tools `vyrn.lock` pins, for what clang builds.
"$real" update --locked || true
one() {
  n=$1 o=$out/$1$x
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
  # A program that hangs ends after 30 seconds, with 142.
  # Windows' bash would write an argument such as `/srv` as a Windows path.
  MSYS2_ARG_CONV_EXCL='*' perl -e 'alarm 30; exec @ARGV' "$o" ${a[@]+"${a[@]}"} < "$i" > "$o.out" 2> "$o.err"
  code=$? e=$root/examples/expected/$n
  if [ "$code" = "$(cat "$e.exit" 2> /dev/null || echo 0)" ] && cmp -s "$o.out" "$e.stdout" && cmp -s "$o.err" "$e.stderr"; then
    echo ok
  else
    echo "differs: $n: exit $code: $(head -c 200 "$o.err" | tr '\n' ' ')"
  fi
  rm -f "$o"
}
export -f one
# What a program does that is not through after a few seconds.
if [ "$(uname)" = Darwin ]; then
  echo "build $(date +%T)"
  time "$real" build --quick "$root/examples/annotatedvalues.vyrn" -o "$out/probe"
  codesign -dvv "$out/probe" 2>&1 | head -12
  echo "run $(date +%T)"
  perl -e 'alarm 40; exec @ARGV' "$out/probe" > "$out/probe.out" 2> "$out/probe.err" &
  p=$!
  sleep 5
  if kill -0 $p 2> /dev/null; then
    ps -o pid,stat,time,wchan,command -p $p
    sample $p 1 2>&1 | head -60
    perl -e 'alarm 60; exec @ARGV' lldb -b -p $p -o "register read" -o "disassemble -p -c 8" -o bt 2>&1 | head -90
    kill -9 $p
  fi
  head -c 300 "$out/probe.out" "$out/probe.err"
fi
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
"$real" build --quick "$out/tls.vyrn" -o "$out/tls$x" && perl -e 'alarm 30; exec @ARGV' "$out/tls$x" | head -c 60 | tee "$out/tls.out"
echo
grep -q "^body: " "$out/tls.out" || { echo "failed: a page over TLS"; bad=1; }

# The processor time of 14 programs and of one that only starts: what Vyrn writes against what clang does, both with
# every check, then Vyrn's with 64-bit addresses, and clang's without the checks that proofs
# remove.
(cd compiler && "$real" update --locked > /dev/null 2>&1) || true
VYRN_WASM2C=$("$real" deps | awk '$1 == "wasm2c" { print $2 }')
VYRN_SIMDE=$("$real" deps | awk '$1 == "simde" { print $2 }')
export VYRN_WASM2C VYRN_SIMDE
# The standard library whose addresses have 64 bits.
cp -R std "$out/std64"
sed 's/^export type Addr = .*/export type Addr = Int64/; s/^export type UAddr = .*/export type UAddr = UInt64/' std/mem.vyrn > "$out/std64/mem.vyrn"
timed="aliascontext=0 nbody=1000000 spectralnorm=1000 fannkuch=10 binarytrees=15 mandelbrot=1200 fasta=500000 matmul=300 sorting=3 wordcount=10 huffman=8 lrucache=400 graphsearch=5 calculator=8 pidigits=1200"
all3() {
  set -- "${1%=*}" "${1#*=}"
  sed -E "s/^let (order|steps) = .*/let \1 = $2/" "$root/examples/$1.vyrn" > "$out/$1.vyrn"
  "$real" build --quick "$out/$1.vyrn" -o "$out/$1-own$x" > "$out/$1-own.log" 2>&1 \
    && VYRN_STD=$out/std64 "$real" build --quick "$out/$1.vyrn" -o "$out/$1-wide$x" > "$out/$1-wide.log" 2>&1 \
    && VYRN_CHECKS=keep "$real" build "$out/$1.vyrn" -o "$out/$1-clang$x" > "$out/$1-clang.log" 2>&1 \
    && "$real" build "$out/$1.vyrn" -o "$out/$1-proofs$x" > "$out/$1-proofs.log" 2>&1 \
    || tail -n 3 "$out/$1"-*.log
}
export -f all3
echo "$timed" | tr ' ' '\n' | xargs -P3 -I{} bash -c 'all3 {}'
python3 scripts/ci/quick_times.py "$out" $(echo "$timed" | sed 's/=[0-9]*//g') || true

# The suites find `vyrn` at a fixed path, so a script stands there and adds the flag.
cd compiler
tests=$(cargo test --release -p vyrn-cli --test all --no-run 2>&1 | sed -n 's/.*(\(.*\))$/\1/p' | tail -1)
[ -z "$x" ] || tests=$(cygpath -u "$tests")
mv "$real" "$real.real"
if [ -n "$x" ]; then
  mv "$real.real" "${real%.exe}.real.exe"
  rustc -O -o "$real" "$root/scripts/ci/quick_vyrn.rs" || exit 1
else
  cat > "$real" <<'S'
#!/bin/bash
if [ "$1" = build ] && [[ " $* " != *" --target "* ]]; then shift; exec "$0.real" build --quick "$@"; fi
exec "$0.real" "$@"
S
  chmod +x "$real"
fi
case $tests in /*) ;; *) tests=$PWD/$tests ;; esac
(cd vyrn-cli && perl -e 'alarm 400; exec @ARGV' "$tests" fetch:: serve:: process:: clib:: parallel:: waits:: net:: allocators:: boundaries:: memory:: traps::) || bad=1
if [ -n "$x" ]; then mv -f "${real%.exe}.real.exe" "$real"; else mv -f "$real.real" "$real"; fi
exit $bad
