/*
 * The whole surface of llama.cpp that tsubame uses, as a C ABI of its own.
 *
 * tsubame does not bind llama.h directly. llama.h passes large parameter
 * structs by value and changes them between commits; a hand-written Rust
 * mirror of those structs would silently go out of sync. This shim is compiled
 * together with the pinned llama.cpp, against its real headers, and exposes
 * only opaque pointers, integers and caller-owned buffers. The Rust side
 * (src/llama.rs) declares exactly the functions below.
 *
 * Every function is safe to call from any thread, but a context must be used
 * by one thread at a time. Strings are UTF-8. No function retains a pointer
 * argument after it returns, except where stated.
 */
#ifndef TSUBAME_LLAMA_H
#define TSUBAME_LLAMA_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Bumped whenever a signature below changes; checked by the Rust side. */
#define TSU_LLAMA_ABI 3
int32_t tsu_llama_abi(void);

/* The llama.cpp commit this library was built from (from llama.cpp.lock). */
const char *tsu_llama_commit(void);

/* Copies llama.cpp's description of the CPU features it was compiled with
 * and found at run time. Returns the full length. */
int32_t tsu_llama_system_info(char *out, int32_t cap);

/*
 * A model file opened once. The same handle is used to hash the file and
 * then to load it, so the bytes that were checked are the bytes that are
 * loaded even if the path is replaced in between.
 */
typedef struct tsu_file tsu_file;
tsu_file *tsu_file_open(const char *path);
/*
 * Takes over a file that is already open for reading: a file descriptor
 * (POSIX) or a file HANDLE (Windows), passed as an integer. The file is
 * read from its start. This is how the inference process, which may not
 * open anything, gets the model: its parent opened the file. Takes
 * ownership of the descriptor in every case: on failure (NULL) it has been
 * closed.
 */
tsu_file *tsu_file_adopt(intptr_t os_handle);
/* Bytes read (0 at end of file), or -1 on error. */
int64_t tsu_file_read(tsu_file *file, uint8_t *buf, size_t cap);
void tsu_file_close(tsu_file *file);

typedef struct tsu_model tsu_model;
/*
 * Loads a GGUF model from `file`, which is rewound first. Takes ownership of
 * `file` in every case (it is closed when the model is freed, or before
 * returning on failure). `gpu_layers` is the number of layers to offload to
 * a GPU backend if one was compiled in; negative means all, 0 means CPU only.
 * `pre_tokenizer`, if not NULL, replaces the model's `tokenizer.ggml.pre`
 * metadata value (`PromptFormat::pre_tokenizer_override` in tsubame-neural
 * says why that is needed).
 * On failure returns NULL and writes a message to `err`.
 */
tsu_model *tsu_model_load(tsu_file *file, int32_t gpu_layers, const char *pre_tokenizer,
                          char *err, size_t err_cap);
void tsu_model_free(tsu_model *model);
int32_t tsu_model_vocab_size(const tsu_model *model);
int32_t tsu_model_context_length(const tsu_model *model);
/* -1 if the vocabulary has no such token. */
int32_t tsu_model_bos(const tsu_model *model);
int32_t tsu_model_eos(const tsu_model *model);
/* Number of tokens, or the negated number needed if `cap` is too small.
 * No special tokens are added and none are parsed out of the text. */
int32_t tsu_model_tokenize(const tsu_model *model, const char *text, int32_t text_len,
                           int32_t *out, int32_t cap);
/* The bytes of one token (not NUL-terminated; may be a partial UTF-8
 * sequence). Returns the length, or the negated length needed. */
int32_t tsu_model_token_bytes(const tsu_model *model, int32_t token, char *out, int32_t cap);

typedef struct tsu_context tsu_context;
/*
 * An inference context with room for `n_ctx` tokens, running on `n_threads`
 * threads. `cancel`, if not NULL, must stay valid until the context is
 * freed: when the pointed-to value becomes non-zero, a running evaluation
 * stops early (CPU backend only).
 */
tsu_context *tsu_context_new(tsu_model *model, int32_t n_ctx, int32_t n_threads,
                             const int32_t *cancel, char *err, size_t err_cap);
void tsu_context_free(tsu_context *ctx);
/*
 * Evaluations from now on run on `n_threads` threads (at least 1). Cheap:
 * llama.cpp starts the threads of an evaluation when it begins.
 */
void tsu_context_set_threads(tsu_context *ctx, int32_t n_threads);

#define TSU_EVAL_OK 0
#define TSU_EVAL_CANCELLED 1
#define TSU_EVAL_NO_ROOM 2
#define TSU_EVAL_FAILED 3
/*
 * Keeps the first `keep` positions of the context's cache, drops the rest,
 * and evaluates `tokens[0..n)` at positions `keep..keep+n`. For every token
 * index `i >= logits_from`, row `i - logits_from` of `logits_out` receives
 * the `vocab_size` logits of the token that follows it. `logits_out` must
 * hold `(n - logits_from) * vocab_size` floats.
 *
 * Returns one of TSU_EVAL_*. After TSU_EVAL_CANCELLED the cache holds the
 * first `keep` positions, as before the call; after TSU_EVAL_NO_ROOM or
 * TSU_EVAL_FAILED it is empty.
 */
int32_t tsu_context_eval(tsu_context *ctx, int32_t keep, const int32_t *tokens, int32_t n,
                         int32_t logits_from, float *logits_out);

#ifdef __cplusplus
}
#endif

#endif
