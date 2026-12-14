// Checks the trimmed word lists (vocab_slim.cpp) on the build machine:
// CLIP (Realistic Vision) and Qwen (FLUX.2 klein) still turn a prompt into
// the right tokens, and a left-out list fails with a clear message.
// Built and run by ci/build-native.sh for the host only.
#include <cstdio>
#include <stdexcept>
#include <string>
#include <vector>

#include "tokenizers/clip_tokenizer.h"
#include "tokenizers/gemma_tokenizer.h"
#include "tokenizers/qwen2_tokenizer.h"

static int failures = 0;

static void expect(Tokenizer& t, const char* name, const std::string& text, const std::vector<int>& want) {
    std::vector<int> got;
    std::string error;
    const bool ok = t.encode(text, got, nullptr, &error);
    std::string shown;
    for (int id : got) shown += std::to_string(id) + " ";
    if (!ok || got != want) {
        std::printf("FAIL %s \"%s\": got [ %s] %s\n", name, text.c_str(), shown.c_str(), error.c_str());
        failures++;
    } else {
        std::printf("ok   %s \"%s\": [ %s]\n", name, text.c_str(), shown.c_str());
    }
}

int main() {
    CLIPTokenizer clip;
    expect(clip, "CLIP", "a photo of a cat", {320, 1125, 539, 320, 2368});
    Qwen2Tokenizer qwen;
    expect(qwen, "Qwen", "Hello world", {9707, 1879});
    try {
        GemmaTokenizer gemma;
        std::printf("FAIL Gemma: loaded, but its word list should be left out\n");
        failures++;
    } catch (const std::runtime_error& e) {
        std::printf("ok   Gemma left out: %s\n", e.what());
    }
    return failures == 0 ? 0 : 1;
}
