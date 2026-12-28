// Flat C ABI over whisper.h and parakeet.h, so Rust never sees their param
// structs. No exception may leave this file.
#include "ggml-backend.h"
#include "ggml-cpu.h"
#include "parakeet.h"
#include "whisper.h"

#include <cstring>
#include <new>

namespace {

// Non-null only while a model is loading on this thread.
thread_local ggml_backend_t * capture = nullptr;

void silence(ggml_log_level, const char *, void *) {}

struct Capture {
    explicit Capture(ggml_backend_t * slot) { capture = slot; }
    ~Capture() { capture = nullptr; }
};

// Arms the CPU backend for one run and always disarms it afterwards.
struct Armed {
    ggml_backend_t cpu;
    Armed(ggml_backend_t cpu, ggml_abort_callback cb, void * data) : cpu(cpu) {
        ggml_backend_cpu_set_abort_callback(cpu, cb, data);
    }
    ~Armed() { ggml_backend_cpu_set_abort_callback(cpu, nullptr, nullptr); }
};

}  // namespace

// whisper.cpp and parakeet.cpp are compiled to call this (see CMakeLists.txt).
extern "C" ggml_backend_t xt_backend_init_by_type(enum ggml_backend_dev_type type, const char * params) {
    ggml_backend_t backend = ggml_backend_init_by_type(type, params);
    if (capture && type == GGML_BACKEND_DEVICE_TYPE_CPU) {
        *capture = backend;
    }
    return backend;
}

extern "C" {

typedef size_t (*xt_read)(void *, void *, size_t);
typedef bool (*xt_eof)(void *);
typedef void (*xt_progress)(void *, int);

struct xt_whisper {
    whisper_context * ctx;
    ggml_backend_t cpu;
};

struct xt_parakeet {
    parakeet_context * ctx;
    ggml_backend_t cpu;
};

struct xt_token {
    int64_t t0;
    int64_t t1;
    const char * text;  // raw vocabulary piece, owned by the context
};

void xt_silence_logs(void) {
    whisper_log_set(silence, nullptr);
    parakeet_log_set(silence, nullptr);
    ggml_log_set(silence, nullptr);
}

void xt_whisper_free(xt_whisper * h) {
    if (h) {
        whisper_free(h->ctx);
        delete h;
    }
}

xt_whisper * xt_whisper_load(void * source, xt_read read, xt_eof eof) {
    try {
        whisper_model_loader loader = {};
        loader.context = source;
        loader.read = read;
        loader.eof = eof;
        loader.close = [](void *) {};

        whisper_context_params params = whisper_context_default_params();
        params.use_gpu = false;

        ggml_backend_t cpu = nullptr;
        Capture guard(&cpu);
        whisper_context * ctx = whisper_init_with_params(&loader, params);
        if (!ctx || !cpu) {
            whisper_free(ctx);
            return nullptr;
        }
        xt_whisper * h = new (std::nothrow) xt_whisper{ctx, cpu};
        if (!h) {
            whisper_free(ctx);
        }
        return h;
    } catch (...) {
        return nullptr;
    }
}

// Returns 0 on success, -100 for an unknown language, -101 for a C++ exception.
int xt_whisper_run(xt_whisper * h, const float * pcm, int n, const char * language, int threads,
                   xt_progress progress, void * progress_data,
                   ggml_abort_callback abort, void * abort_data) {
    try {
        const bool automatic = std::strcmp(language, "auto") == 0;
        if (!automatic && whisper_lang_id(language) < 0) {
            return -100;
        }

        whisper_full_params params = whisper_full_default_params(WHISPER_SAMPLING_BEAM_SEARCH);
        params.beam_search.beam_size = 5;
        params.n_threads = threads;
        params.language = whisper_is_multilingual(h->ctx) ? language : "en";
        params.translate = false;
        params.print_special = false;
        params.print_progress = false;
        params.print_realtime = false;
        params.print_timestamps = false;
        struct Progress {
            xt_progress cb;
            void * data;
        } state{progress, progress_data};
        params.progress_callback = [](whisper_context *, whisper_state *, int percent, void * p) {
            Progress * state = static_cast<Progress *>(p);
            state->cb(state->data, percent);
        };
        params.progress_callback_user_data = &state;
        params.abort_callback = abort;
        params.abort_callback_user_data = abort_data;

        Armed armed(h->cpu, abort, abort_data);
        return whisper_full(h->ctx, params, pcm, n);
    } catch (...) {
        return -101;
    }
}

int xt_whisper_segments(xt_whisper * h) { return whisper_full_n_segments(h->ctx); }

// Times are in units of 10 ms.
const char * xt_whisper_segment(xt_whisper * h, int i, int64_t * t0, int64_t * t1) {
    *t0 = whisper_full_get_segment_t0(h->ctx, i);
    *t1 = whisper_full_get_segment_t1(h->ctx, i);
    return whisper_full_get_segment_text(h->ctx, i);
}

void xt_parakeet_free(xt_parakeet * h) {
    if (h) {
        parakeet_free(h->ctx);
        delete h;
    }
}

xt_parakeet * xt_parakeet_load(void * source, xt_read read, xt_eof eof) {
    try {
        parakeet_model_loader loader = {};
        loader.context = source;
        loader.read = read;
        loader.eof = eof;
        loader.close = [](void *) {};

        parakeet_context_params params = parakeet_context_default_params();
        params.use_gpu = false;

        ggml_backend_t cpu = nullptr;
        Capture guard(&cpu);
        parakeet_context * ctx = parakeet_init_with_params(&loader, params);
        if (!ctx || !cpu) {
            parakeet_free(ctx);
            return nullptr;
        }
        xt_parakeet * h = new (std::nothrow) xt_parakeet{ctx, cpu};
        if (!h) {
            parakeet_free(ctx);
        }
        return h;
    } catch (...) {
        return nullptr;
    }
}

int xt_parakeet_run(xt_parakeet * h, const float * pcm, int n, int threads,
                    ggml_abort_callback abort, void * abort_data) {
    try {
        parakeet_full_params params = parakeet_full_default_params(PARAKEET_SAMPLING_GREEDY);
        params.n_threads = threads;
        params.no_context = true;
        params.abort_callback = abort;
        params.abort_callback_user_data = abort_data;

        Armed armed(h->cpu, abort, abort_data);
        return parakeet_full(h->ctx, params, pcm, n);
    } catch (...) {
        return -101;
    }
}

int xt_parakeet_segments(xt_parakeet * h) { return parakeet_full_n_segments(h->ctx); }

int xt_parakeet_tokens(xt_parakeet * h, int segment) {
    return parakeet_full_n_tokens(h->ctx, segment);
}

// Times are in units of 10 ms (mel frames) from the start of the chunk.
xt_token xt_parakeet_token(xt_parakeet * h, int segment, int i) {
    const parakeet_token_data data = parakeet_full_get_token_data(h->ctx, segment, i);
    return {data.t0, data.t1, parakeet_token_to_str(h->ctx, data.id)};
}

// Writes the printable form of a vocabulary piece and returns its full length.
int xt_parakeet_piece(const char * piece, char * out, int capacity) {
    try {
        return parakeet_token_to_text(piece, false, out, capacity);
    } catch (...) {
        return 0;
    }
}

}  // extern "C"
