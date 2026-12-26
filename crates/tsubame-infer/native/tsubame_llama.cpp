// Implementation of tsubame_llama.h over the pinned llama.cpp.
//
// Written for tsubame; not derived from any other project's bindings.

#include "tsubame_llama.h"

#include "llama.h"

#include <algorithm>
#include <atomic>
#include <cstdio>
#include <cstring>
#include <mutex>
#include <string>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <fcntl.h>
#include <io.h>
#else
#include <unistd.h>
#endif

#ifndef TSU_LLAMA_COMMIT
#define TSU_LLAMA_COMMIT "unknown"
#endif

struct tsu_file {
    FILE *fp;
};

struct tsu_model {
    llama_model *model;
    const llama_vocab *vocab;
    tsu_file *file;
};

struct tsu_context {
    tsu_model *model;
    llama_context *ctx;
    llama_batch_ext *batch;
    const int32_t *cancel;
    int32_t n_ctx;
    int32_t n_vocab;
};

namespace {

std::mutex g_log_mutex;
std::string g_last_error;

// llama.cpp prints progress and diagnostics to stderr by default. An input
// method must stay quiet, so everything is dropped except errors, and those
// are kept only to be returned through the `err` arguments.
void log_sink(enum ggml_log_level level, const char *text, void *) {
    if (level != GGML_LOG_LEVEL_ERROR || text == nullptr) {
        return;
    }
    std::lock_guard<std::mutex> lock(g_log_mutex);
    // A failure is usually reported as a few lines, the cause first.
    if (g_last_error.size() < 1024) {
        g_last_error.append(text);
    }
}

void init_backend() {
    static std::once_flag once;
    std::call_once(once, [] {
        llama_log_set(log_sink, nullptr);
        llama_backend_init();
    });
}

void clear_last_error() {
    std::lock_guard<std::mutex> lock(g_log_mutex);
    g_last_error.clear();
}

void set_error(char *err, size_t cap, const char *what) {
    if (err == nullptr || cap == 0) {
        return;
    }
    std::string message(what);
    {
        std::lock_guard<std::mutex> lock(g_log_mutex);
        if (!g_last_error.empty()) {
            message += ": ";
            message += g_last_error;
        }
    }
    for (char &c : message) {
        if (c == '\n' || c == '\r') {
            c = ' ';
        }
    }
    while (!message.empty() && message.back() == ' ') {
        message.pop_back();
    }
    size_t n = std::min(cap - 1, message.size());
    std::memcpy(err, message.data(), n);
    err[n] = '\0';
}

int32_t copy_out(const std::string &text, char *out, int32_t cap) {
    if (out != nullptr && cap > 0) {
        size_t n = std::min(static_cast<size_t>(cap), text.size());
        std::memcpy(out, text.data(), n);
    }
    return static_cast<int32_t>(text.size());
}

bool abort_requested(void *data) {
    const tsu_context *ctx = static_cast<const tsu_context *>(data);
    // The flag is written by another thread through a Rust atomic of the
    // same size and alignment.
    const std::atomic<int32_t> *flag =
        reinterpret_cast<const std::atomic<int32_t> *>(ctx->cancel);
    return flag != nullptr && flag->load(std::memory_order_relaxed) != 0;
}

} // namespace

extern "C" {

int32_t tsu_llama_abi(void) {
    return TSU_LLAMA_ABI;
}

const char *tsu_llama_commit(void) {
    return TSU_LLAMA_COMMIT;
}

int32_t tsu_llama_system_info(char *out, int32_t cap) {
    init_backend();
    const char *info = llama_print_system_info();
    return copy_out(info != nullptr ? info : "", out, cap);
}

tsu_file *tsu_file_open(const char *path) {
    if (path == nullptr) {
        return nullptr;
    }
    FILE *fp = nullptr;
#ifdef _WIN32
    // fopen takes the ANSI code page on Windows; convert so that any path
    // works.
    int wide_len = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, nullptr, 0);
    if (wide_len <= 0) {
        return nullptr;
    }
    std::wstring wide(static_cast<size_t>(wide_len), L'\0');
    MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, path, -1, &wide[0], wide_len);
    fp = _wfopen(wide.c_str(), L"rb");
#else
    fp = std::fopen(path, "rb");
#endif
    if (fp == nullptr) {
        return nullptr;
    }
    return new tsu_file{fp};
}

tsu_file *tsu_file_adopt(intptr_t os_handle) {
    FILE *fp = nullptr;
#ifdef _WIN32
    int fd = _open_osfhandle(os_handle, _O_RDONLY | _O_BINARY);
    if (fd < 0) {
        CloseHandle(reinterpret_cast<HANDLE>(os_handle));
        return nullptr;
    }
    fp = _fdopen(fd, "rb");
    if (fp == nullptr) {
        // Closes the handle with it.
        _close(fd);
        return nullptr;
    }
#else
    int fd = static_cast<int>(os_handle);
    fp = fdopen(fd, "rb");
    if (fp == nullptr) {
        close(fd);
        return nullptr;
    }
#endif
    if (std::fseek(fp, 0, SEEK_SET) != 0) {
        // Not a regular file. The stream owns the descriptor by now.
        std::fclose(fp);
        return nullptr;
    }
    return new tsu_file{fp};
}

int64_t tsu_file_read(tsu_file *file, uint8_t *buf, size_t cap) {
    if (file == nullptr || buf == nullptr) {
        return -1;
    }
    size_t n = std::fread(buf, 1, cap, file->fp);
    if (n == 0 && std::ferror(file->fp)) {
        return -1;
    }
    return static_cast<int64_t>(n);
}

void tsu_file_close(tsu_file *file) {
    if (file != nullptr) {
        std::fclose(file->fp);
        delete file;
    }
}

tsu_model *tsu_model_load(tsu_file *file, int32_t gpu_layers, const char *pre_tokenizer,
                          char *err, size_t err_cap) {
    if (file == nullptr) {
        set_error(err, err_cap, "no model file");
        return nullptr;
    }
    init_backend();
    clear_last_error();
    if (std::fseek(file->fp, 0, SEEK_SET) != 0) {
        tsu_file_close(file);
        set_error(err, err_cap, "cannot rewind the model file");
        return nullptr;
    }
    llama_model_params params = llama_model_default_params();
    params.n_gpu_layers = gpu_layers;
    params.progress_callback = nullptr;
    // The list is terminated by an entry with an empty key.
    llama_model_kv_override overrides[2] = {};
    if (pre_tokenizer != nullptr) {
        if (std::strlen(pre_tokenizer) >= sizeof(overrides[0].val_str)) {
            tsu_file_close(file);
            set_error(err, err_cap, "pre-tokenizer name too long");
            return nullptr;
        }
        overrides[0].tag = LLAMA_KV_OVERRIDE_TYPE_STR;
        std::strcpy(overrides[0].key, "tokenizer.ggml.pre");
        std::strcpy(overrides[0].val_str, pre_tokenizer);
        params.kv_overrides = overrides;
    }
    llama_model *model = llama_model_load_from_file_ptr(file->fp, params);
    if (model == nullptr) {
        set_error(err, err_cap, "llama.cpp could not load the model");
        tsu_file_close(file);
        return nullptr;
    }
    return new tsu_model{model, llama_model_get_vocab(model), file};
}

void tsu_model_free(tsu_model *model) {
    if (model != nullptr) {
        llama_model_free(model->model);
        tsu_file_close(model->file);
        delete model;
    }
}

int32_t tsu_model_vocab_size(const tsu_model *model) {
    return llama_vocab_n_tokens(model->vocab);
}

int32_t tsu_model_context_length(const tsu_model *model) {
    return llama_model_n_ctx_train(model->model);
}

int32_t tsu_model_bos(const tsu_model *model) {
    llama_token token = llama_vocab_bos(model->vocab);
    return token == LLAMA_TOKEN_NULL ? -1 : token;
}

int32_t tsu_model_eos(const tsu_model *model) {
    llama_token token = llama_vocab_eos(model->vocab);
    return token == LLAMA_TOKEN_NULL ? -1 : token;
}

int32_t tsu_model_tokenize(const tsu_model *model, const char *text, int32_t text_len,
                           int32_t *out, int32_t cap) {
    return llama_tokenize(model->vocab, text, text_len, out, cap,
                          /*add_special=*/false, /*parse_special=*/false);
}

int32_t tsu_model_token_bytes(const tsu_model *model, int32_t token, char *out, int32_t cap) {
    return llama_token_to_piece(model->vocab, token, out, cap, /*lstrip=*/0, /*special=*/true);
}

tsu_context *tsu_context_new(tsu_model *model, int32_t n_ctx, int32_t n_threads,
                             const int32_t *cancel, char *err, size_t err_cap) {
    if (model == nullptr || n_ctx <= 0 || n_threads <= 0) {
        set_error(err, err_cap, "invalid context parameters");
        return nullptr;
    }
    clear_last_error();
    llama_context_params params = llama_context_default_params();
    params.n_ctx = static_cast<uint32_t>(n_ctx);
    // One call of tsu_context_eval is one batch, of any length that fits.
    params.n_batch = static_cast<uint32_t>(n_ctx);
    params.n_ubatch = static_cast<uint32_t>(n_ctx);
    params.n_seq_max = 1;
    params.n_threads = n_threads;
    params.n_threads_batch = n_threads;
    params.no_perf = true;

    tsu_context *ctx = new tsu_context{model, nullptr, nullptr, cancel, n_ctx,
                                       llama_vocab_n_tokens(model->vocab)};
    ctx->ctx = llama_init_from_model(model->model, params);
    if (ctx->ctx == nullptr) {
        set_error(err, err_cap, "llama.cpp could not create a context");
        delete ctx;
        return nullptr;
    }
    ctx->batch = llama_batch_ext_init(ctx->ctx);
    if (ctx->batch == nullptr) {
        set_error(err, err_cap, "llama.cpp could not create a batch");
        llama_free(ctx->ctx);
        delete ctx;
        return nullptr;
    }
    if (cancel != nullptr) {
        llama_set_abort_callback(ctx->ctx, abort_requested, ctx);
    }
    return ctx;
}

void tsu_context_set_threads(tsu_context *ctx, int32_t n_threads) {
    if (ctx != nullptr) {
        int32_t n = std::max<int32_t>(n_threads, 1);
        llama_set_n_threads(ctx->ctx, n, n);
    }
}

void tsu_context_free(tsu_context *ctx) {
    if (ctx != nullptr) {
        llama_batch_ext_free(ctx->batch);
        llama_free(ctx->ctx);
        delete ctx;
    }
}

int32_t tsu_context_eval(tsu_context *ctx, int32_t keep, const int32_t *tokens, int32_t n,
                         int32_t logits_from, float *logits_out) {
    llama_memory_t memory = llama_get_memory(ctx->ctx);
    if (keep < 0 || n <= 0 || tokens == nullptr || logits_from < 0 || logits_from > n ||
        (logits_from < n && logits_out == nullptr)) {
        llama_memory_clear(memory, false);
        return TSU_EVAL_FAILED;
    }
    if (keep > ctx->n_ctx - n) {
        llama_memory_clear(memory, false);
        return TSU_EVAL_NO_ROOM;
    }
    if (keep == 0) {
        llama_memory_clear(memory, false);
    } else if (!llama_memory_seq_rm(memory, 0, keep, -1)) {
        llama_memory_clear(memory, false);
        return TSU_EVAL_FAILED;
    }

    llama_batch_ext_clear(ctx->batch);
    for (int32_t i = 0; i < n; i++) {
        int32_t index = llama_batch_ext_add_token(ctx->batch, 0, tokens[i]);
        llama_pos pos = keep + i;
        if (index != i || !llama_batch_ext_set_pos(ctx->batch, index, &pos) ||
            !llama_batch_ext_set_output_logits(ctx->batch, index, i >= logits_from)) {
            llama_memory_clear(memory, false);
            return TSU_EVAL_FAILED;
        }
    }

    int32_t status = llama_process(ctx->ctx, LLAMA_PROCESS_TYPE_DECODE, ctx->batch);
    if (status == 2) {
        // Stopped by the cancel flag. llama.cpp has removed the positions
        // this batch was writing (from `keep` on, the batch being a single
        // micro-batch); the `keep` positions before them were not touched
        // and stay, so that the next request, which usually shares them, does
        // not evaluate them again. A machine busy enough for requests to be
        // cancelled one after another is the one that can least afford that.
        return TSU_EVAL_CANCELLED;
    }
    if (status != 0) {
        llama_memory_clear(memory, false);
        return status == 1 ? TSU_EVAL_NO_ROOM : TSU_EVAL_FAILED;
    }
    for (int32_t i = logits_from; i < n; i++) {
        const float *row = llama_get_logits_ith(ctx->ctx, i);
        if (row == nullptr) {
            llama_memory_clear(memory, false);
            return TSU_EVAL_FAILED;
        }
        std::memcpy(logits_out + static_cast<size_t>(i - logits_from) * ctx->n_vocab, row,
                    sizeof(float) * static_cast<size_t>(ctx->n_vocab));
    }
    return TSU_EVAL_OK;
}

} // extern "C"
