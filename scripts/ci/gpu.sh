#!/bin/sh
# The programs of compiler/vyrn-cli/tests/gpu, the shared kernels of
# std/kerneltests among them, on every Vulkan device of the host against the CPU,
# and each module they build against spirv-val. A CI runner has no GPU: Mesa's
# lavapipe runs the shaders on the CPU. Run from the repository root.
set -eu
if ! command -v spirv-val > /dev/null || ! ls /usr/share/vulkan/icd.d/lvp_icd* > /dev/null 2>&1; then
  sudo apt-get update -qq
  sudo apt-get install -yqq --no-install-recommends spirv-tools libvulkan1 mesa-vulkan-drivers
fi
# LLVM picks the shader's instructions by the CPU's model, and a virtual machine
# may mask one: on a Xeon with no avx512_fp16, lavapipe emitted `vmovsh`.
export GALLIUM_OVERRIDE_CPU_CAPS=avx
cd compiler
[ -n "${VYRN_TESTS:-}" ] || cargo build --quiet --release -p vyrn-cli
export VYRN_REQUIRE_TOOLS=1
sh ../scripts/ci/nextest.sh release run --success-output final --run-ignored only \
  -E 'package(vyrn-cli) & binary(gpu)'
