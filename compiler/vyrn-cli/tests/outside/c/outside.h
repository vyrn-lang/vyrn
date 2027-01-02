#include <stdint.h>

/* Opens the memory that `handle` names with a Vulkan device of its own, on the GPU `device`, and
   adds `by` to each of the `n` numbers there. Takes the handle over. 0 if it can not. */
int32_t outside_add(int64_t handle, int64_t bytes, const char* device, int64_t n, int32_t by);
