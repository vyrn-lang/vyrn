#!/bin/sh
# Each kernel of compiler/vyrn-cli/tests/spirv/kernels.vyrn, built with
# `vyrn build --target spirv`, accepted by spirv-val and run on every Vulkan
# device of the host against `vyrn run`. A CI runner has no GPU: Mesa's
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
VYRN_REQUIRE_TOOLS=1 cargo test --quiet --release -p vyrn-cli --test spirv -- --ignored --nocapture
