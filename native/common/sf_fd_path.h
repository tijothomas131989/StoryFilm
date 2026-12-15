// See sf_fd_path.c: reading picked model files in place.
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

// How many times a "/proc/self/fd/N" path could not be opened again and
// was read through the open file instead.
int sf_fd_path_fallbacks(void);
// How many times such a path opened again directly.
int sf_fd_path_reopened(void);

#ifdef __cplusplus
}
#endif
