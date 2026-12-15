// StoryFilm language engine: a tiny C API over llama.cpp.
// Built as libsf_llm.so with its own copy of ggml; only sf_llm_* is exported.
#pragma once

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct sf_llm sf_llm;

typedef struct {
    int32_t prompt_tokens;
    int32_t generated_tokens;
    double prompt_ms;    // reading the prompt
    double generate_ms;  // writing the answer
} sf_llm_stats;

// Called with each new piece of text. Return false to stop early.
typedef bool (*sf_llm_piece_cb)(const char* piece, void* user);

// Called while the prompt is read: before the first batch (done = 0) and
// after each batch of up to 512 tokens. Return false to stop early.
typedef bool (*sf_llm_read_cb)(int32_t done, int32_t total, void* user);

// "llama.cpp <label>" and the CPU features in use. Static string.
const char* sf_llm_version(void);

// Loads a GGUF model (memory-mapped). Returns NULL and fills err on failure.
sf_llm* sf_llm_load(const char* model_path, int32_t n_ctx, int32_t n_threads, char* err, size_t err_len);

// Writes an answer to an already formatted prompt (chat markers included).
// grammar: GBNF text with a "root" rule, or NULL for free text.
// max_tokens is cut to the room left in the context.
// temperature <= 0 picks the most likely token each time.
// read_cb and cb may be NULL; both get the same user pointer.
// Returns 0 when done, 1 when stopped by a callback, -1 on error (see err).
int32_t sf_llm_generate(sf_llm* llm, const char* prompt, const char* grammar, int32_t max_tokens,
                        float temperature, uint32_t seed, sf_llm_read_cb read_cb, sf_llm_piece_cb cb,
                        void* user, sf_llm_stats* stats, char* err, size_t err_len);

void sf_llm_free(sf_llm* llm);

// How "/proc/self/fd/N" paths were opened (see native/common/sf_fd_path.c):
// read through the open file because Android refused to open them again,
// or opened again directly.
int32_t sf_llm_fd_fallbacks(void);
int32_t sf_llm_fd_reopened(void);

#ifdef __cplusplus
}
#endif
