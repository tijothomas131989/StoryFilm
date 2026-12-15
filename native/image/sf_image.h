// StoryFilm picture engine: a tiny C API over stable-diffusion.cpp.
// Built as libsf_image.so with its own copy of ggml; only sf_image_* is exported.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct sf_image sf_image;

// What the engine is doing, for sf_image_progress_cb.
enum {
    SF_IMAGE_SAMPLING = 0,  // painting: done/total are steps
    SF_IMAGE_LOADING = 1,   // loading the weights: done/total are tensors
    SF_IMAGE_OTHER = 2,     // reading the prompt, decoding the picture, ...
};

// Called as the work moves on. Return false to cancel.
typedef bool (*sf_image_progress_cb)(int32_t stage, int32_t done, int32_t total, void* user);

// "stable-diffusion.cpp <label>". Static string.
const char* sf_image_version(void);

// Options are lines of "type:key=value", where type is s (text), i (whole
// number), f (number), b (0 or 1) or l (LoRA: "path|strength", key "loras").
// Keys are stable-diffusion.cpp's C API keys (docs/guides/c_api.md).
//
// Creates the engine. Model files load on the first generate call.
sf_image* sf_image_create(const char* options, char* err, size_t err_len);

// Paints one picture into rgb (width*height*3 bytes, rows top to bottom).
// Returns 0 on success, 1 when cancelled, -1 on error (see err).
int32_t sf_image_generate(sf_image* img, const char* options, uint8_t* rgb, size_t rgb_cap, int32_t* width,
                          int32_t* height, sf_image_progress_cb cb, void* user, char* err, size_t err_len);

void sf_image_free(sf_image* img);

// Checks that the engine can read the model file at path (a picked file is
// "/proc/self/fd/N"): reads every tensor with stable-diffusion.cpp's own
// reader (several threads) into a converted copy at scratch_path, deleted
// afterwards, and maps the file into memory as painting does.
// Returns 0 when all worked, -1 otherwise (see err).
int32_t sf_image_read_check(const char* path, const char* scratch_path, char* err, size_t err_len);

// Runs a DGL script (stable-diffusion.cpp's Diffusion Graph Language; the
// only way it runs AnimateDiff). settings are "key=value" lines for
// sd_dgl_ctx_set (n_threads, enable_mmap, ...). Models are released after
// their last use in the script. main() must return a dict whose "frames"
// field is a U8 video [3, width, height, frames]; the frames are copied into
// rgb one after another (each width*height*3 bytes, rows top to bottom).
// Returns 0 on success, 1 when cancelled, -1 on error (see err).
int32_t sf_image_dgl_run(const char* script, const char* settings, uint8_t* rgb, size_t rgb_cap, int32_t* width,
                         int32_t* height, int32_t* frames, sf_image_progress_cb cb, void* user, char* err,
                         size_t err_len);

// Checks a DGL script's syntax and types without loading any model.
// Returns 0 when it is valid, -1 otherwise (see err).
int32_t sf_image_dgl_check(const char* script, char* err, size_t err_len);

// How "/proc/self/fd/N" paths were opened (see native/common/sf_fd_path.c):
// read through the open file because Android refused to open them again,
// or opened again directly.
int32_t sf_image_fd_fallbacks(void);
int32_t sf_image_fd_reopened(void);

#ifdef __cplusplus
}
#endif
