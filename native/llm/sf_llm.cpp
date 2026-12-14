// StoryFilm language engine. See sf_llm.h.
#include "sf_llm.h"
#include "sf_fd_path.h"

#include <chrono>
#include <climits>
#include <cstdarg>
#include <cstdio>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>

#include "llama.h"

#ifdef __ANDROID__
#include <android/log.h>
#endif

#ifndef SF_LLAMA_LABEL
#define SF_LLAMA_LABEL "unknown"
#endif

namespace {

using Clock = std::chrono::steady_clock;

double ms_since(Clock::time_point t0) {
    return std::chrono::duration<double, std::milli>(Clock::now() - t0).count();
}

void set_err(char* err, size_t len, const char* fmt, ...) {
    if (!err || len == 0) return;
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(err, len, fmt, ap);
    va_end(ap);
}

void log_cb(enum ggml_log_level level, const char* text, void*) {
    if (level < GGML_LOG_LEVEL_WARN) return;
#ifdef __ANDROID__
    __android_log_write(level >= GGML_LOG_LEVEL_ERROR ? ANDROID_LOG_ERROR : ANDROID_LOG_WARN, "sf_llm", text);
#else
    fputs(text, stderr);
#endif
}

std::once_flag g_init;

void init_once() {
    std::call_once(g_init, [] {
        llama_log_set(log_cb, nullptr);
        llama_backend_init();
    });
}

}  // namespace

struct sf_llm {
    llama_model* model = nullptr;
    llama_context* ctx = nullptr;
    llama_batch_ext* batch = nullptr;
    int32_t n_batch = 0;
};

extern "C" const char* sf_llm_version(void) {
    static std::string v;
    static std::once_flag once;
    std::call_once(once, [] {
        init_once();
        v = std::string("llama.cpp ") + SF_LLAMA_LABEL + " | " + llama_print_system_info();
    });
    return v.c_str();
}

extern "C" sf_llm* sf_llm_load(const char* model_path, int32_t n_ctx, int32_t n_threads, char* err,
                               size_t err_len) {
    init_once();
    if (!model_path || n_ctx < 256 || n_threads < 1) {
        set_err(err, err_len, "bad arguments");
        return nullptr;
    }
    llama_model_params mp = llama_model_default_params();
    mp.n_gpu_layers = 0;
    mp.load_mode = LLAMA_LOAD_MODE_MMAP;  // weights stay in the file, not in app memory
    mp.lazy_mode = LLAMA_LAZY_MODE_AUTO;
    llama_model* model = llama_model_load_from_file(model_path, mp);
    if (!model) {
        set_err(err, err_len, "could not load the model file");
        return nullptr;
    }
    llama_context_params cp = llama_context_default_params();
    cp.n_ctx = (uint32_t) n_ctx;
    cp.n_batch = 512;
    cp.n_ubatch = 512;
    cp.n_threads = n_threads;
    cp.n_threads_batch = n_threads;
    llama_context* ctx = llama_init_from_model(model, cp);
    if (!ctx) {
        llama_model_free(model);
        set_err(err, err_len, "not enough memory for the model context");
        return nullptr;
    }
    auto* llm = new sf_llm();
    llm->model = model;
    llm->ctx = ctx;
    llm->batch = llama_batch_ext_init(ctx);
    llm->n_batch = (int32_t) cp.n_batch;
    return llm;
}

namespace {

constexpr int32_t STOPPED = INT32_MIN;

// Feeds tokens[0..n) at positions pos0.. and asks for logits of the last one.
// read_cb (may be NULL) hears how many are read; returns STOPPED if it says stop.
int32_t feed(sf_llm* llm, const llama_token* tokens, int32_t n, llama_pos pos0,
             sf_llm_read_cb read_cb = nullptr, void* user = nullptr) {
    if (read_cb && !read_cb(0, n, user)) return STOPPED;
    for (int32_t start = 0; start < n; start += llm->n_batch) {
        const int32_t count = std::min(llm->n_batch, n - start);
        llama_batch_ext_clear(llm->batch);
        for (int32_t i = 0; i < count; ++i) {
            const int32_t idx = llama_batch_ext_add_token(llm->batch, 0, tokens[start + i]);
            const llama_pos pos = pos0 + start + i;
            llama_batch_ext_set_pos(llm->batch, idx, &pos);
        }
        if (start + count == n) {
            llama_batch_ext_set_output_logits(llm->batch, count - 1, true);
        }
        const int32_t ret = llama_process(llm->ctx, LLAMA_PROCESS_TYPE_DECODE, llm->batch);
        if (ret != 0) return ret;
        if (read_cb && !read_cb(start + count, n, user)) return STOPPED;
    }
    return 0;
}

}  // namespace

extern "C" int32_t sf_llm_generate(sf_llm* llm, const char* prompt, const char* grammar, int32_t max_tokens,
                                   float temperature, uint32_t seed, sf_llm_read_cb read_cb,
                                   sf_llm_piece_cb cb, void* user, sf_llm_stats* stats, char* err,
                                   size_t err_len) {
    if (!llm || !prompt || max_tokens < 1) {
        set_err(err, err_len, "bad arguments");
        return -1;
    }
    sf_llm_stats local{};
    sf_llm_stats& st = stats ? *stats : local;
    st = sf_llm_stats{};

    const llama_vocab* vocab = llama_model_get_vocab(llm->model);
    llama_memory_clear(llama_get_memory(llm->ctx), true);

    // Tokenize (adds BOS when the model wants it; reads chat markers as special tokens).
    const int32_t plen = (int32_t) strlen(prompt);
    int32_t n = -llama_tokenize(vocab, prompt, plen, nullptr, 0, true, true);
    if (n <= 0) {
        set_err(err, err_len, "could not read the prompt");
        return -1;
    }
    std::vector<llama_token> tokens((size_t) n);
    if (llama_tokenize(vocab, prompt, plen, tokens.data(), n, true, true) < 0) {
        set_err(err, err_len, "could not read the prompt");
        return -1;
    }
    const int32_t n_ctx = (int32_t) llama_n_ctx(llm->ctx);
    // The answer gets whatever room is left, up to max_tokens.
    if (n + 64 > n_ctx) {
        set_err(err, err_len, "the text is too long for this model (%d tokens, room for %d)", n, n_ctx);
        return -1;
    }
    if (n + max_tokens > n_ctx) max_tokens = n_ctx - n;
    st.prompt_tokens = n;

    llama_sampler* chain = llama_sampler_chain_init(llama_sampler_chain_default_params());
    if (grammar && grammar[0]) {
        llama_sampler* g = llama_sampler_init_grammar(vocab, grammar, "root");
        if (!g) {
            llama_sampler_free(chain);
            set_err(err, err_len, "the answer format (grammar) is not valid");
            return -1;
        }
        llama_sampler_chain_add(chain, g);
    }
    if (temperature <= 0.0f) {
        llama_sampler_chain_add(chain, llama_sampler_init_greedy());
    } else {
        llama_sampler_chain_add(chain, llama_sampler_init_top_k(40));
        llama_sampler_chain_add(chain, llama_sampler_init_top_p(0.95f, 1));
        llama_sampler_chain_add(chain, llama_sampler_init_temp(temperature));
        llama_sampler_chain_add(chain, llama_sampler_init_dist(seed));
    }

    auto t0 = Clock::now();
    int32_t ret = feed(llm, tokens.data(), n, 0, read_cb, user);
    st.prompt_ms = ms_since(t0);
    if (ret == STOPPED) {
        llama_sampler_free(chain);
        return 1;
    }
    if (ret != 0) {
        llama_sampler_free(chain);
        set_err(err, err_len, "the model stopped while reading (code %d)", ret);
        return -1;
    }

    int32_t result = 0;
    llama_pos pos = n;
    t0 = Clock::now();
    char buf[256];
    for (int32_t i = 0; i < max_tokens; ++i) {
        const llama_token tok = llama_sampler_sample(chain, llm->ctx, -1);
        if (llama_vocab_is_eog(vocab, tok)) break;
        st.generated_tokens++;
        const int32_t len = llama_token_to_piece(vocab, tok, buf, sizeof(buf) - 1, 0, false);
        if (len > 0) {
            buf[len] = '\0';
            if (cb && !cb(buf, user)) {
                result = 1;
                break;
            }
        }
        ret = feed(llm, &tok, 1, pos++);
        if (ret != 0) {
            set_err(err, err_len, "the model stopped while writing (code %d)", ret);
            result = -1;
            break;
        }
    }
    st.generate_ms = ms_since(t0);
    llama_sampler_free(chain);
    return result;
}

extern "C" void sf_llm_free(sf_llm* llm) {
    if (!llm) return;
    if (llm->batch) llama_batch_ext_free(llm->batch);
    if (llm->ctx) llama_free(llm->ctx);
    if (llm->model) llama_model_free(llm->model);
    delete llm;
}

extern "C" int32_t sf_llm_fd_fallbacks(void) { return sf_fd_path_fallbacks(); }
extern "C" int32_t sf_llm_fd_reopened(void) { return sf_fd_path_reopened(); }
