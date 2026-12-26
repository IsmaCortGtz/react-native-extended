#include "rnx_ffi.h"

#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct ValidationCtx {
  int events;
  bool abort_on_entry;
} ValidationCtx;

static bool on_validation_event(const char* event_json, void* user_data) {
  ValidationCtx* ctx = (ValidationCtx*)user_data;
  ctx->events += 1;
  if (ctx->abort_on_entry && strstr(event_json, "\"type\":\"entry\"") != NULL) {
    return false;
  }
  return true;
}

typedef struct ChainCtx {
  RnxRuntimeHandle* runtime;
  pthread_mutex_t mu;
  pthread_cond_t cv;
  bool done;
  bool ok;
  uint8_t codec;
  uint8_t output[128];
  size_t output_len;
  char error_json[512];
  int host_calls;
  uint64_t pending_call_id;
  bool has_pending_call;
  bool auto_resolve;
} ChainCtx;

static void on_host_call(
    void* user_data,
    uint64_t call_id,
    const char* meta_json,
    const uint8_t* payload_ptr,
    size_t payload_len) {
  (void)meta_json;
  (void)payload_ptr;
  (void)payload_len;
  ChainCtx* ctx = (ChainCtx*)user_data;
  pthread_mutex_lock(&ctx->mu);
  ctx->host_calls += 1;
  ctx->pending_call_id = call_id;
  ctx->has_pending_call = true;
  pthread_cond_broadcast(&ctx->cv);
  pthread_mutex_unlock(&ctx->mu);
}

static void on_invoke_complete(
    void* user_data,
    bool ok,
    uint8_t codec,
    const uint8_t* payload_ptr,
    size_t payload_len,
    const char* meta_json,
    const char* error_json) {
  (void)meta_json;
  ChainCtx* ctx = (ChainCtx*)user_data;
  pthread_mutex_lock(&ctx->mu);
  ctx->done = true;
  ctx->ok = ok;
  ctx->codec = codec;
  if (ok && payload_ptr != NULL && payload_len <= sizeof(ctx->output)) {
    memcpy(ctx->output, payload_ptr, payload_len);
    ctx->output_len = payload_len;
  }
  if (!ok && error_json != NULL) {
    strncpy(ctx->error_json, error_json, sizeof(ctx->error_json) - 1);
    ctx->error_json[sizeof(ctx->error_json) - 1] = '\0';
  }
  pthread_cond_broadcast(&ctx->cv);
  pthread_mutex_unlock(&ctx->mu);
}

static uint8_t* read_entire_file(const char* path, size_t* out_len) {
  FILE* f = fopen(path, "rb");
  if (f == NULL) {
    return NULL;
  }
  if (fseek(f, 0, SEEK_END) != 0) {
    fclose(f);
    return NULL;
  }
  long size = ftell(f);
  if (size < 0 || fseek(f, 0, SEEK_SET) != 0) {
    fclose(f);
    return NULL;
  }
  uint8_t* buf = (uint8_t*)malloc((size_t)size);
  if (buf == NULL) {
    fclose(f);
    return NULL;
  }
  size_t read = fread(buf, 1, (size_t)size, f);
  fclose(f);
  if (read != (size_t)size) {
    free(buf);
    return NULL;
  }
  *out_len = read;
  return buf;
}

static int fail(const char* msg) {
  fprintf(stderr, "c_ffi_host FAIL: %s\n", msg);
  return 1;
}

int main(int argc, char** argv) {
  if (argc < 2) {
    return fail("usage: c_ffi_host <corpus_dir>");
  }
  const char* corpus = argv[1];

  char* ver = rnx_core_version();
  if (ver == NULL || strlen(ver) == 0) {
    return fail("rnx_core_version returned empty string");
  }
  printf("rnx_core_version=%s\n", ver);
  rnx_string_free(ver);

  char zip_uri[1024];
  char staging[1024];
  char dest_ok[1024];
  char dest_abort[1024];
  snprintf(zip_uri, sizeof(zip_uri), "file://%s/valid_unsigned.zip", corpus);
  snprintf(staging, sizeof(staging), "%s/c-staging", corpus);
  snprintf(dest_ok, sizeof(dest_ok), "%s/c-dest-ok", corpus);
  snprintf(dest_abort, sizeof(dest_abort), "%s/c-dest-abort", corpus);

  ValidationCtx ok_ctx = {0, false};
  RnxJsonResult val_res = rnx_validate_and_extract_file(
      zip_uri,
      staging,
      dest_ok,
      "{\"appVersion\":\"1.0.0\"}",
      NULL,
      on_validation_event,
      &ok_ctx);
  if (!val_res.ok || val_res.json == NULL || strstr(val_res.json, "com.example.demo") == NULL) {
    fprintf(stderr, "json=%s\n", val_res.json ? val_res.json : "NULL");
    rnx_json_result_free(&val_res);
    return fail("streaming validation failed");
  }
  if (ok_ctx.events == 0) {
    rnx_json_result_free(&val_res);
    return fail("expected validation events");
  }
  rnx_json_result_free(&val_res);

  ValidationCtx abort_ctx = {0, true};
  RnxJsonResult abort_res = rnx_validate_and_extract_file(
      zip_uri,
      staging,
      dest_abort,
      "{\"appVersion\":\"1.0.0\"}",
      NULL,
      on_validation_event,
      &abort_ctx);
  if (abort_res.ok || abort_res.json == NULL ||
      strstr(abort_res.json, "OPERATION_ABORTED") == NULL) {
    fprintf(stderr, "abort_json=%s\n", abort_res.json ? abort_res.json : "NULL");
    rnx_json_result_free(&abort_res);
    return fail("expected OPERATION_ABORTED on callback cancellation");
  }
  rnx_json_result_free(&abort_res);

  char wasm_path[1024];
  snprintf(wasm_path, sizeof(wasm_path), "%s/host_chain.wasm", corpus);
  size_t wasm_len = 0;
  uint8_t* wasm = read_entire_file(wasm_path, &wasm_len);
  if (wasm == NULL) {
    return fail("failed to read host_chain.wasm");
  }

  RnxRuntimeHandle* rt = rnx_runtime_new();
  RnxJsonResult r1 = rnx_runtime_register_host_function(
      rt,
      "{\"name\":\"kv.get\",\"requiredPermission\":\"kv.read\",\"defaultCodec\":\"raw\",\"isAsync\":true}");
  RnxJsonResult r2 = rnx_runtime_register_host_function(
      rt,
      "{\"name\":\"kv.transform\",\"requiredPermission\":\"kv.write\",\"defaultCodec\":\"raw\",\"isAsync\":true}");
  if (!r1.ok || !r2.ok) {
    return fail("failed to register host functions");
  }
  rnx_json_result_free(&r1);
  rnx_json_result_free(&r2);

  ChainCtx chain;
  memset(&chain, 0, sizeof(chain));
  chain.runtime = rt;
  chain.auto_resolve = true;
  pthread_mutex_init(&chain.mu, NULL);
  pthread_cond_init(&chain.cv, NULL);

  const char* key_json =
      "{\"extensionId\":\"com.example.demo\",\"functionName\":\"chain\",\"sha256\":\"c-host\"}";
  const char* req_json =
      "{\"extensionId\":\"com.example.demo\",\"effectivePermissions\":[\"kv.read\",\"kv.write\"],"
      "\"codec\":\"raw\",\"limits\":{\"maxMemoryPages\":16,\"maxTableElements\":1024,"
      "\"fuelLimit\":1000000,\"timeoutMs\":3000,\"maxPayloadBytes\":1048576,"
      "\"verifyOnLoad\":\"wasm-only\"}}";
  const uint8_t seed[] = "seed";

  bool started = rnx_runtime_invoke_bytes_async(
      rt,
      key_json,
      wasm,
      wasm_len,
      req_json,
      seed,
      4,
      NULL,
      on_host_call,
      on_invoke_complete,
      &chain);
  if (!started) {
    return fail("failed to start async invocation");
  }

  int resolved_count = 0;
  pthread_mutex_lock(&chain.mu);
  while (!chain.done) {
    if (chain.has_pending_call) {
      uint64_t cid = chain.pending_call_id;
      chain.has_pending_call = false;
      resolved_count += 1;
      pthread_mutex_unlock(&chain.mu);

      const uint8_t* reply = (resolved_count == 1) ? (const uint8_t*)"c-mid" : (const uint8_t*)"c-end";
      size_t reply_len = 5;
      if (!rnx_runtime_resolve_host_call(rt, cid, RNX_CODEC_RAW, reply, reply_len)) {
        return fail("rnx_runtime_resolve_host_call returned false");
      }
      pthread_mutex_lock(&chain.mu);
    } else {
      pthread_cond_wait(&chain.cv, &chain.mu);
    }
  }
  pthread_mutex_unlock(&chain.mu);

  if (!chain.ok || chain.host_calls != 2 || chain.output_len != 5 ||
      memcmp(chain.output, "c-end", 5) != 0) {
    fprintf(stderr, "ok=%d calls=%d err=%s\n", chain.ok, chain.host_calls, chain.error_json);
    return fail("chained async host call result mismatch");
  }

  // Timeout check when host call is never resolved.
  ChainCtx timeout_ctx;
  memset(&timeout_ctx, 0, sizeof(timeout_ctx));
  timeout_ctx.runtime = rt;
  pthread_mutex_init(&timeout_ctx.mu, NULL);
  pthread_cond_init(&timeout_ctx.cv, NULL);
  const char* timeout_req =
      "{\"extensionId\":\"com.example.demo\",\"effectivePermissions\":[\"kv.read\",\"kv.write\"],"
      "\"codec\":\"raw\",\"limits\":{\"maxMemoryPages\":16,\"maxTableElements\":1024,"
      "\"fuelLimit\":1000000,\"timeoutMs\":150,\"maxPayloadBytes\":1048576,"
      "\"verifyOnLoad\":\"wasm-only\"}}";

  if (!rnx_runtime_invoke_bytes_async(
          rt,
          key_json,
          NULL,
          0,
          timeout_req,
          seed,
          4,
          NULL,
          on_host_call,
          on_invoke_complete,
          &timeout_ctx)) {
    return fail("failed to start timeout invocation");
  }

  pthread_mutex_lock(&timeout_ctx.mu);
  while (!timeout_ctx.done) {
    pthread_cond_wait(&timeout_ctx.cv, &timeout_ctx.mu);
  }
  pthread_mutex_unlock(&timeout_ctx.mu);

  if (timeout_ctx.ok || strstr(timeout_ctx.error_json, "WASM_TIMEOUT") == NULL) {
    fprintf(stderr, "timeout_err=%s\n", timeout_ctx.error_json);
    return fail("expected WASM_TIMEOUT");
  }

  pthread_mutex_destroy(&chain.mu);
  pthread_cond_destroy(&chain.cv);
  pthread_mutex_destroy(&timeout_ctx.mu);
  pthread_cond_destroy(&timeout_ctx.cv);
  free(wasm);
  rnx_runtime_free(rt);
  printf("c_ffi_host PASS\n");
  return 0;
}
