// StoryFilm picture engine. See sf_image.h.
#include "sf_image.h"

#include <cerrno>
#include <exception>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <string>
#include <vector>

#include "sf_fd_path.h"
#include "stable-diffusion.h"

#include <fcntl.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

#ifdef __ANDROID__
#include <android/log.h>
#endif

#ifndef SF_SD_LABEL
#define SF_SD_LABEL "unknown"
#endif

namespace {

void set_err(char* err, size_t len, const char* fmt, ...) {
    if (!err || len == 0) return;
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(err, len, fmt, ap);
    va_end(ap);
}

// The last error line the engine logged: often the only place the real
// reason is (for example a missing file).
std::mutex g_log_mutex;
std::string g_last_log_error;

void log_cb(enum sd_log_level_t level, const char* text, void*) {
    if (level < SD_LOG_WARN) return;
    if (level >= SD_LOG_ERROR && text) {
        std::lock_guard<std::mutex> lock(g_log_mutex);
        g_last_log_error = text;
        while (!g_last_log_error.empty() && (g_last_log_error.back() == '\n' || g_last_log_error.back() == ' ')) {
            g_last_log_error.pop_back();
        }
        // Drop the " --- file.cpp:32" source location.
        const size_t at = g_last_log_error.rfind(" --- ");
        if (at != std::string::npos) g_last_log_error.erase(at);
    }
#ifdef __ANDROID__
    __android_log_write(level >= SD_LOG_ERROR ? ANDROID_LOG_ERROR : ANDROID_LOG_WARN, "sf_image", text);
#else
    fputs(text, stderr);
#endif
}

std::once_flag g_init;

void init_once() {
    std::call_once(g_init, [] { sd_set_log_callback(log_cb, nullptr, false); });
}

const char* last_error() {
    const char* e = sd_get_last_error();
    if (e && e[0]) return e;
    static thread_local std::string copy;
    {
        std::lock_guard<std::mutex> lock(g_log_mutex);
        copy = g_last_log_error;
    }
    return copy.empty() ? "unknown error" : copy.c_str();
}

void clear_log_error() {
    std::lock_guard<std::mutex> lock(g_log_mutex);
    g_last_log_error.clear();
}

// Applies "type:key=value" lines to an option object.
bool apply_options(sd_opt_t* opt, const char* text, char* err, size_t err_len) {
    if (!text) return true;
    std::string all(text);
    size_t start = 0;
    while (start <= all.size()) {
        size_t end = all.find('\n', start);
        if (end == std::string::npos) end = all.size();
        std::string line = all.substr(start, end - start);
        start = end + 1;
        if (!line.empty() && line.back() == '\r') line.pop_back();
        if (line.empty()) continue;
        const size_t colon = line.find(':');
        const size_t eq = line.find('=');
        if (colon != 1 || eq == std::string::npos || eq < 3) {
            set_err(err, err_len, "bad option line: %s", line.c_str());
            return false;
        }
        const char type = line[0];
        const std::string key = line.substr(2, eq - 2);
        const std::string value = line.substr(eq + 1);
        sd_status_t st;
        switch (type) {
            case 's':
                st = sd_opt_set_string(opt, key.c_str(), value.c_str());
                break;
            case 'i':
                st = sd_opt_set_int(opt, key.c_str(), strtoll(value.c_str(), nullptr, 10));
                break;
            case 'f':
                st = sd_opt_set_float(opt, key.c_str(), strtod(value.c_str(), nullptr));
                break;
            case 'b':
                st = sd_opt_set_bool(opt, key.c_str(), value == "1" || value == "true");
                break;
            case 'l': {
                const size_t bar = value.rfind('|');
                const std::string path = value.substr(0, bar);
                sd_lora_t lora{};
                lora.is_high_noise = false;
                lora.multiplier = bar == std::string::npos ? 1.0f : strtof(value.c_str() + bar + 1, nullptr);
                lora.path = path.c_str();
                st = sd_opt_set_loras(opt, key.c_str(), &lora, 1);
                break;
            }
            default:
                set_err(err, err_len, "bad option type in: %s", line.c_str());
                return false;
        }
        if (st != SD_STATUS_OK) {
            set_err(err, err_len, "option %s: %s", key.c_str(), last_error());
            return false;
        }
    }
    return true;
}

struct ProgressBridge {
    sf_image* owner;
    sf_image_progress_cb cb;
    void* user;
};

}  // namespace

struct sf_image {
    sd_ctx_t* ctx = nullptr;
    ProgressBridge bridge{};
    // Weight loading may report from a worker thread: one call at a time.
    std::mutex cb_mutex;
};

extern "C" const char* sf_image_version(void) {
    return "stable-diffusion.cpp " SF_SD_LABEL;
}

extern "C" sf_image* sf_image_create(const char* options, char* err, size_t err_len) {
    init_once();
    sd_ctx_opt_t* opt = sd_ctx_opt_create();
    if (!opt) {
        set_err(err, err_len, "out of memory");
        return nullptr;
    }
    if (!apply_options(opt, options, err, err_len)) {
        sd_opt_free(opt);
        return nullptr;
    }
    sd_ctx_t* ctx = nullptr;
    clear_log_error();
    const sd_status_t st = sd_ctx_create(opt, &ctx);
    sd_opt_free(opt);
    if (st != SD_STATUS_OK || !ctx) {
        set_err(err, err_len, "could not set up the picture model: %s", last_error());
        return nullptr;
    }
    auto* img = new sf_image();
    img->ctx = ctx;
    return img;
}

static void on_progress(const sd_generation_progress_t* p, void* data) {
    auto* b = static_cast<ProgressBridge*>(data);
    if (!b || !b->cb || !p || !p->stage) return;
    const int32_t stage = strcmp(p->stage, "sampling") == 0  ? SF_IMAGE_SAMPLING
                          : strcmp(p->stage, "loading") == 0 ? SF_IMAGE_LOADING
                                                             : SF_IMAGE_OTHER;
    std::lock_guard<std::mutex> lock(b->owner->cb_mutex);
    if (!b->cb(stage, (int32_t) p->completed, (int32_t) p->total, b->user)) {
        sd_cancel_generation(b->owner->ctx, SD_CANCEL_ALL);
    }
}

extern "C" int32_t sf_image_generate(sf_image* img, const char* options, uint8_t* rgb, size_t rgb_cap,
                                     int32_t* width, int32_t* height, sf_image_progress_cb cb, void* user,
                                     char* err, size_t err_len) {
    if (!img || !rgb || !width || !height) {
        set_err(err, err_len, "bad arguments");
        return -1;
    }
    sd_img_gen_opt_t* opt = sd_img_gen_opt_create();
    if (!opt) {
        set_err(err, err_len, "out of memory");
        return -1;
    }
    if (!apply_options(opt, options, err, err_len)) {
        sd_opt_free(opt);
        return -1;
    }
    img->bridge = ProgressBridge{img, cb, user};
    sd_progress_options_t popt{};
    popt.console_progress = false;
    sd_ctx_set_progress_callback(img->ctx, on_progress, &img->bridge, &popt);

    sd_result_t* result = nullptr;
    clear_log_error();
    const sd_status_t st = sd_generate_image(img->ctx, opt, &result);
    sd_opt_free(opt);
    sd_ctx_set_progress_callback(img->ctx, nullptr, nullptr, nullptr);
    sd_cancel_generation(img->ctx, SD_CANCEL_RESET);
    if (st == SD_STATUS_CANCELLED) {
        sd_result_free(result);
        return 1;
    }
    if (st != SD_STATUS_OK || !result || sd_result_get_image_count(result) < 1) {
        set_err(err, err_len, "%s", last_error());
        sd_result_free(result);
        return -1;
    }
    const sd_tensor_t* t = sd_result_get_image(result, 0);
    // Images are U8 [C, W, H]: channels change fastest, then x, then y.
    if (!t || sd_tensor_type(t) != SD_TENSOR_U8 || sd_tensor_rank(t) != 3) {
        set_err(err, err_len, "unexpected picture format");
        sd_result_free(result);
        return -1;
    }
    const int64_t c = sd_tensor_dim(t, 0), w = sd_tensor_dim(t, 1), h = sd_tensor_dim(t, 2);
    if (c < 3 || w < 1 || h < 1 || (size_t) (w * h * 3) > rgb_cap) {
        set_err(err, err_len, "picture size %lldx%lld does not fit", (long long) w, (long long) h);
        sd_result_free(result);
        return -1;
    }
    const auto* src = static_cast<const uint8_t*>(sd_tensor_data(t));
    for (int64_t i = 0; i < w * h; ++i) {
        rgb[i * 3 + 0] = src[i * c + 0];
        rgb[i * 3 + 1] = src[i * c + 1];
        rgb[i * 3 + 2] = src[i * c + 2];
    }
    *width = (int32_t) w;
    *height = (int32_t) h;
    sd_result_free(result);
    return 0;
}

extern "C" void sf_image_free(sf_image* img) {
    if (!img) return;
    if (img->ctx) sd_ctx_free(img->ctx);
    delete img;
}

namespace {

struct DglBridge {
    sd_dgl_ctx_t* ctx;
    sf_image_progress_cb cb;
    void* user;
    std::mutex mutex;
};

void on_dgl_progress(const sd_generation_progress_t* p, void* data) {
    auto* b = static_cast<DglBridge*>(data);
    if (!b || !b->cb || !p || !p->stage) return;
    const int32_t stage = strcmp(p->stage, "sampling") == 0  ? SF_IMAGE_SAMPLING
                          : strcmp(p->stage, "loading") == 0 ? SF_IMAGE_LOADING
                                                             : SF_IMAGE_OTHER;
    std::lock_guard<std::mutex> lock(b->mutex);
    if (!b->cb(stage, (int32_t) p->completed, (int32_t) p->total, b->user)) {
        sd_dgl_ctx_cancel(b->ctx);
    }
}

// Applies "key=value" lines to a DGL context.
bool apply_dgl_settings(sd_dgl_ctx_t* ctx, const char* text, char* err, size_t err_len) {
    if (!text) return true;
    std::string all(text);
    size_t start = 0;
    while (start <= all.size()) {
        size_t end = all.find('\n', start);
        if (end == std::string::npos) end = all.size();
        std::string line = all.substr(start, end - start);
        start = end + 1;
        if (!line.empty() && line.back() == '\r') line.pop_back();
        if (line.empty()) continue;
        const size_t eq = line.find('=');
        if (eq == std::string::npos || eq == 0) {
            set_err(err, err_len, "bad setting line: %s", line.c_str());
            return false;
        }
        const std::string key = line.substr(0, eq);
        if (!sd_dgl_ctx_set(ctx, key.c_str(), line.c_str() + eq + 1)) {
            set_err(err, err_len, "setting %s: %s", key.c_str(), last_error());
            return false;
        }
    }
    return true;
}

}  // namespace

extern "C" int32_t sf_image_dgl_run(const char* script, const char* settings, uint8_t* rgb, size_t rgb_cap,
                                    int32_t* width, int32_t* height, int32_t* frames, sf_image_progress_cb cb,
                                    void* user, char* err, size_t err_len) {
    if (!script || !rgb || !width || !height || !frames) {
        set_err(err, err_len, "bad arguments");
        return -1;
    }
    init_once();
    clear_log_error();
    sd_dgl_ctx_t* ctx = sd_dgl_ctx_create_once();
    if (!ctx) {
        set_err(err, err_len, "could not set up DGL: %s", last_error());
        return -1;
    }
    if (!apply_dgl_settings(ctx, settings, err, err_len)) {
        sd_dgl_ctx_free(ctx);
        return -1;
    }
    DglBridge bridge;
    bridge.ctx = ctx;
    bridge.cb = cb;
    bridge.user = user;
    sd_progress_options_t popt{};
    popt.console_progress = false;
    sd_dgl_ctx_set_progress_callback(ctx, on_dgl_progress, &bridge, &popt);

    sd_dgl_result_t* result = nullptr;
    const sd_status_t st = sd_dgl_run(ctx, script, nullptr, 0, &result);
    int32_t rc = -1;
    if (st == SD_STATUS_CANCELLED) {
        rc = 1;
    } else if (st != SD_STATUS_OK || !result) {
        set_err(err, err_len, "%s", last_error());
    } else {
        const sd_dgl_value_t* field = sd_dgl_value_field(sd_dgl_result_root(result), "frames");
        const sd_tensor_t* t = field ? sd_dgl_value_tensor(field) : nullptr;
        const size_t rank = t ? sd_tensor_rank(t) : 0;
        if (!t || sd_tensor_type(t) != SD_TENSOR_U8 || (rank != 3 && rank != 4) || sd_tensor_dim(t, 0) != 3) {
            set_err(err, err_len, "the script did not return frames as a U8 video");
        } else {
            // A single picture is [3, width, height]: one frame.
            const int64_t w = sd_tensor_dim(t, 1), h = sd_tensor_dim(t, 2), f = rank == 4 ? sd_tensor_dim(t, 3) : 1;
            const size_t bytes = (size_t) (w * h * 3 * f);
            if (w < 1 || h < 1 || f < 1 || bytes > rgb_cap || sd_tensor_byte_size(t) < bytes) {
                set_err(err, err_len, "video %lldx%lld, %lld frames, does not fit", (long long) w, (long long) h,
                        (long long) f);
            } else {
                memcpy(rgb, sd_tensor_data(t), bytes);
                *width = (int32_t) w;
                *height = (int32_t) h;
                *frames = (int32_t) f;
                rc = 0;
            }
        }
    }
    sd_dgl_result_free(result);
    sd_dgl_ctx_set_progress_callback(ctx, nullptr, nullptr, nullptr);
    sd_dgl_ctx_free(ctx);
    return rc;
}

extern "C" int32_t sf_image_dgl_check(const char* script, char* err, size_t err_len) {
    if (!script) {
        set_err(err, err_len, "bad arguments");
        return -1;
    }
    init_once();
    clear_log_error();
    if (sd_dgl_check(script, false) != SD_STATUS_OK) {
        set_err(err, err_len, "%s", last_error());
        return -1;
    }
    return 0;
}

extern "C" int32_t sf_image_fd_fallbacks(void) { return sf_fd_path_fallbacks(); }
extern "C" int32_t sf_image_fd_reopened(void) { return sf_fd_path_reopened(); }

namespace {

// Maps the file (open + fstat + mmap, as stable-diffusion.cpp does) and
// compares its first and last bytes with what stdio reads.
bool mapped_matches_read(const char* path, char* err, size_t err_len) {
    const int fd = open(path, O_RDONLY);
    if (fd < 0) {
        set_err(err, err_len, "open failed: %s", strerror(errno));
        return false;
    }
    struct stat st {};
    if (fstat(fd, &st) != 0 || st.st_size <= 0) {
        set_err(err, err_len, "fstat failed: %s", strerror(errno));
        close(fd);
        return false;
    }
    const size_t size = (size_t) st.st_size;
    void* map = mmap(nullptr, size, PROT_READ, MAP_PRIVATE, fd, 0);
    close(fd);
    if (map == MAP_FAILED) {
        set_err(err, err_len, "mmap failed: %s", strerror(errno));
        return false;
    }
    bool ok = false;
    FILE* f = fopen(path, "rb");
    if (!f) {
        set_err(err, err_len, "fopen failed: %s", strerror(errno));
    } else {
        const size_t n = size < 4096 ? size : 4096;
        std::vector<uint8_t> head(n), tail(n);
        const bool read = fread(head.data(), 1, n, f) == n && fseeko(f, (off_t) (size - n), SEEK_SET) == 0 &&
                          fread(tail.data(), 1, n, f) == n;
        const auto* m = static_cast<const uint8_t*>(map);
        if (!read) {
            set_err(err, err_len, "reading with stdio failed");
        } else if (memcmp(head.data(), m, n) != 0 || memcmp(tail.data(), m + size - n, n) != 0) {
            set_err(err, err_len, "the mapped file differs from the file read");
        } else {
            ok = true;
        }
        fclose(f);
    }
    munmap(map, size);
    return ok;
}

}  // namespace

extern "C" int32_t sf_image_read_check(const char* path, const char* scratch_path, char* err, size_t err_len) {
    init_once();
    clear_log_error();
    if (!path || !scratch_path) {
        set_err(err, err_len, "no file");
        return -1;
    }
    if (!mapped_matches_read(path, err, err_len)) return -1;
    bool converted = false;
    try {
        converted = convert(path, nullptr, scratch_path, SD_TYPE_F32, "", false);
    } catch (const std::exception& e) {
        set_err(err, err_len, "stable-diffusion.cpp could not read the file: %s", e.what());
        remove(scratch_path);
        return -1;
    } catch (...) {
        set_err(err, err_len, "stable-diffusion.cpp could not read the file (unknown error)");
        remove(scratch_path);
        return -1;
    }
    remove(scratch_path);
    if (!converted) {
        set_err(err, err_len, "stable-diffusion.cpp could not read the file: %s", last_error());
        return -1;
    }
    return 0;
}
