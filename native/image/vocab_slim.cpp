// Replaces stable-diffusion.cpp's src/tokenizers/vocab/vocab.cpp in our build.
//
// The original file builds eight tokenizer word lists into the library
// (about 29 MB). StoryFilm's picture models only need two:
//   CLIP  - Stable Diffusion 1.5 models (Realistic Vision)
//   Qwen  - FLUX.2 klein (its text encoder is Qwen3)
// The others (UMT5, T5, Gemma, Mistral) belong to models we do not offer.
// If one of those models is ever loaded, the picture model fails to load
// with the message below instead of drawing from an empty word list.
// To add a model that needs one: include its .hpp here again (see
// docs/DECISIONS.md, D18) and check the APK size budget in ci/apk-size.json.
#include <stdexcept>
#include <string>

#include "core/console_output.h"
#include "tokenizers/vocab/vocab.h"
#include "tokenizers/vocab/clip_merges.hpp"
#include "tokenizers/vocab/qwen_merges.hpp"

std::string load_clip_merges() {
    return std::string(reinterpret_cast<const char*>(clip_merges_utf8_c_str), sizeof(clip_merges_utf8_c_str));
}

std::string load_qwen2_merges() {
    return std::string(reinterpret_cast<const char*>(qwen2_merges_utf8_c_str), sizeof(qwen2_merges_utf8_c_str));
}

[[noreturn]] static void left_out(const char* name) {
    LOG_ERROR("this picture model needs the %s word list, which StoryFilm leaves out to keep the app small", name);
    throw std::runtime_error(std::string("this picture model needs the ") + name +
                             " word list, which StoryFilm leaves out to keep the app small");
}

std::string load_mistral_merges() { left_out("Mistral"); }
std::string load_mistral_vocab_json() { left_out("Mistral"); }
std::string load_t5_tokenizer_json() { left_out("T5"); }
std::string load_umt5_tokenizer_json() { left_out("UMT5"); }
std::string load_gemma_merges() { left_out("Gemma"); }
std::string load_gemma_vocab_json() { left_out("Gemma"); }
