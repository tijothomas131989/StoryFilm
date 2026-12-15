// Lets the engines read model files the person picked with Android's file
// picker, in place, without a second copy.
//
// Rust opens a picked file through Android (a file descriptor, N) and hands
// the engine the path "/proc/self/fd/N". Linux can usually open that path
// again. Android may refuse it for files in shared storage, because this
// app has no storage permission. Then these wrappers read through the file
// that is already open:
//   fopen  -> a FILE with its own read position (pread), so engine threads
//             that read the same file at once do not disturb each other;
//   open   -> a copy of the descriptor (the engines only map it, mmap);
//   stat   -> fstat on the open file;
//   fileno -> the descriptor behind such a FILE (llama.cpp maps it).
// Every other path, and every write, goes straight to the C library.
//
// The linker sends the engines' calls here (-Wl,--wrap=..., Android only).
#define _BSD_SOURCE 1  // funopen64 in Android's stdio.h
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#ifdef __ANDROID__
#include <android/log.h>
#define SF_LOG(...) __android_log_print(ANDROID_LOG_INFO, "StoryFilm", __VA_ARGS__)
#else
#define SF_LOG(...) (fprintf(stderr, __VA_ARGS__), fputc('\n', stderr))
#endif

#include "sf_fd_path.h"

int sf_fd_path_fallbacks(void);
int sf_fd_path_reopened(void);

#ifndef __ANDROID__
// The build machine opens /proc/self/fd paths again itself: no wrappers.
int sf_fd_path_fallbacks(void) { return 0; }
int sf_fd_path_reopened(void) { return 0; }
#else

// Android's C library (API 24+); declared here too in case the header
// hides it.
FILE* funopen64(const void* cookie, int (*read_fn)(void*, char*, int), int (*write_fn)(void*, const char*, int),
                off64_t (*seek_fn)(void*, off64_t, int), int (*close_fn)(void*));

FILE* __real_fopen(const char* path, const char* mode);
int __real_open(const char* path, int flags, ...);
int __real___open_2(const char* path, int flags);
int __real_stat(const char* path, struct stat* st);
int __real_fileno(FILE* f);

static atomic_int g_fallbacks;
static atomic_int g_reopened;

int sf_fd_path_fallbacks(void) { return atomic_load(&g_fallbacks); }
int sf_fd_path_reopened(void) { return atomic_load(&g_reopened); }

// N for "/proc/self/fd/N", else -1.
static int fd_of(const char* path) {
    static const char prefix[] = "/proc/self/fd/";
    if (!path || strncmp(path, prefix, sizeof prefix - 1) != 0) return -1;
    const char* p = path + sizeof prefix - 1;
    if (*p == '\0') return -1;
    long n = 0;
    for (; *p; ++p) {
        if (*p < '0' || *p > '9' || n > 1000000) return -1;
        n = n * 10 + (*p - '0');
    }
    return (int)n;
}

static int read_only(const char* mode) { return mode && mode[0] == 'r' && !strchr(mode, '+'); }

static void note_fallback(const char* what, const char* path, int err) {
    if (atomic_fetch_add(&g_fallbacks, 1) == 0) {
        SF_LOG("model file %s: opening %s again was refused (%s); reading through the open file", what, path,
               strerror(err));
    }
}

static void note_reopened(const char* path) {
    if (atomic_fetch_add(&g_reopened, 1) == 0) SF_LOG("model file: %s opened again directly", path);
}

// ---- FILE with its own position over a shared descriptor ----

struct cookie {
    int fd;     // our own copy (dup), closed with the FILE
    off_t pos;
};

#define MAX_FILES 64
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static struct {
    FILE* f;
    struct cookie* c;
} g_files[MAX_FILES];

static int c_read(void* p, char* buf, int n) {
    struct cookie* c = p;
    ssize_t got;
    do {
        got = pread(c->fd, buf, (size_t)n, c->pos);
    } while (got < 0 && errno == EINTR);
    if (got > 0) c->pos += got;
    return (int)got;
}

static off64_t c_seek(void* p, off64_t off, int whence) {
    struct cookie* c = p;
    off_t base = 0;
    if (whence == SEEK_CUR) {
        base = c->pos;
    } else if (whence == SEEK_END) {
        struct stat st;
        if (fstat(c->fd, &st) != 0) return -1;
        base = st.st_size;
    } else if (whence != SEEK_SET) {
        errno = EINVAL;
        return -1;
    }
    off_t next = base + off;
    if (next < 0) {
        errno = EINVAL;
        return -1;
    }
    c->pos = next;
    return next;
}

static int c_close(void* p) {
    struct cookie* c = p;
    pthread_mutex_lock(&g_lock);
    for (int i = 0; i < MAX_FILES; ++i) {
        if (g_files[i].c == c) {
            g_files[i].f = NULL;
            g_files[i].c = NULL;
        }
    }
    pthread_mutex_unlock(&g_lock);
    int r = close(c->fd);
    free(c);
    return r;
}

static FILE* open_shared(int fd) {
    struct cookie* c = calloc(1, sizeof *c);
    if (!c) return NULL;
    c->fd = fcntl(fd, F_DUPFD_CLOEXEC, 3);
    if (c->fd < 0) {
        free(c);
        return NULL;
    }
    FILE* f = funopen64(c, c_read, NULL, c_seek, c_close);
    if (!f) {
        int e = errno;
        close(c->fd);
        free(c);
        errno = e;
        return NULL;
    }
    pthread_mutex_lock(&g_lock);
    for (int i = 0; i < MAX_FILES; ++i) {
        if (!g_files[i].f) {
            g_files[i].f = f;
            g_files[i].c = c;
            break;
        }
    }
    pthread_mutex_unlock(&g_lock);
    return f;
}

// ---- the wrappers ----

FILE* __wrap_fopen(const char* path, const char* mode) {
    int fd = fd_of(path);
    if (fd < 0 || !read_only(mode)) return __real_fopen(path, mode);
    FILE* f = __real_fopen(path, mode);
    if (f) {
        note_reopened(path);
        return f;
    }
    note_fallback("fopen", path, errno);
    return open_shared(fd);
}

static int open_fallback(const char* path, int flags) {
    note_fallback("open", path, errno);
    int fd = fcntl(fd_of(path), F_DUPFD_CLOEXEC, 3);
    if (fd >= 0) lseek(fd, 0, SEEK_SET);
    return fd;
}

int __wrap_open(const char* path, int flags, ...) {
    int mode = 0;
#ifdef O_TMPFILE
    const int needs_mode = flags & (O_CREAT | O_TMPFILE);
#else
    const int needs_mode = flags & O_CREAT;
#endif
    if (needs_mode) {
        va_list ap;
        va_start(ap, flags);
        mode = va_arg(ap, int);
        va_end(ap);
    }
    int fd = __real_open(path, flags, mode);
    if (fd >= 0 || fd_of(path) < 0 || (flags & O_ACCMODE) != O_RDONLY) {
        if (fd >= 0 && fd_of(path) >= 0) note_reopened(path);
        return fd;
    }
    return open_fallback(path, flags);
}

int __wrap___open_2(const char* path, int flags) {
    int fd = __real___open_2(path, flags);
    if (fd >= 0 || fd_of(path) < 0 || (flags & O_ACCMODE) != O_RDONLY) {
        if (fd >= 0 && fd_of(path) >= 0) note_reopened(path);
        return fd;
    }
    return open_fallback(path, flags);
}

int __wrap_stat(const char* path, struct stat* st) {
    int r = __real_stat(path, st);
    int fd;
    if (r == 0 || (fd = fd_of(path)) < 0) return r;
    return fstat(fd, st);
}

int __wrap_fileno(FILE* f) {
    pthread_mutex_lock(&g_lock);
    for (int i = 0; i < MAX_FILES; ++i) {
        if (g_files[i].f == f) {
            int fd = g_files[i].c->fd;
            pthread_mutex_unlock(&g_lock);
            return fd;
        }
    }
    pthread_mutex_unlock(&g_lock);
    return __real_fileno(f);
}

#endif  // __ANDROID__
