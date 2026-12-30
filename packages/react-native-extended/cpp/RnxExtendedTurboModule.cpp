#include "RnxExtendedTurboModule.h"

#include <cstring>
#include <mutex>
#include <utility>

namespace rnx {

namespace {
std::mutex& sandboxMutex() {
  static std::mutex mu;
  return mu;
}

std::string& sandboxStorage() {
  static std::string root;
  return root;
}
} // namespace

void setDefaultSandboxRoot(const std::string& path) {
  std::lock_guard<std::mutex> lock(sandboxMutex());
  sandboxStorage() = path;
}

std::string getDefaultSandboxRoot() {
  std::lock_guard<std::mutex> lock(sandboxMutex());
  return sandboxStorage();
}

#if RNX_HAS_RN_TURBOMODULE

using facebook::jsi::ArrayBuffer;
using facebook::jsi::Function;
using facebook::jsi::MutableBuffer;
using facebook::jsi::Object;
using facebook::jsi::Runtime;
using facebook::jsi::String;
using facebook::jsi::Value;
using facebook::react::CallInvoker;
using facebook::react::TurboModule;

namespace {

class VectorMutableBuffer : public MutableBuffer {
 public:
  explicit VectorMutableBuffer(std::vector<uint8_t> data) : data_(std::move(data)) {}

  size_t size() const override { return data_.size(); }
  uint8_t* data() override { return data_.data(); }

 private:
  std::vector<uint8_t> data_;
};

Codec parseCodecValue(double numeric) {
  if (numeric == 0.0) {
    return Codec::Raw;
  }
  if (numeric == 1.0) {
    return Codec::Msgpack;
  }
  return Codec::Json;
}

} // namespace

ArrayBuffer RnxExtendedTurboModule::makeArrayBuffer(
    Runtime& rt,
    const std::vector<uint8_t>& bytes) {
  return ArrayBuffer(rt, std::make_shared<VectorMutableBuffer>(bytes));
}

std::vector<uint8_t> RnxExtendedTurboModule::readArrayBuffer(
    Runtime& rt,
    const Value& value) {
  if (!value.isObject()) {
    return {};
  }
  Object obj = value.asObject(rt);
  if (!obj.isArrayBuffer(rt)) {
    return {};
  }
  ArrayBuffer buf = obj.getArrayBuffer(rt);
  const uint8_t* ptr = buf.data(rt);
  const size_t len = buf.size(rt);
  if (ptr == nullptr || len == 0) {
    return {};
  }
  return std::vector<uint8_t>(ptr, ptr + len);
}

std::string RnxExtendedTurboModule::resolvedSandboxRoot() const {
  return sandboxRoot_.empty() ? getDefaultSandboxRoot() : sandboxRoot_;
}

RnxExtendedTurboModule::~RnxExtendedTurboModule() {
  if (!dispatchers_) {
    return;
  }
  std::lock_guard<std::mutex> lock(dispatchers_->mutex);
  dispatchers_->disposed = true;
  dispatchers_->hostCallDispatcher.reset();
  dispatchers_->validationEventDispatcher.reset();
}

RnxExtendedTurboModule::RnxExtendedTurboModule(
    std::shared_ptr<CallInvoker> jsInvoker,
    std::string sandboxRoot)
    : TurboModule(kModuleName, std::move(jsInvoker)),
      bridge_(std::make_shared<RnxExtendedBridge>()),
      sandboxRoot_(std::move(sandboxRoot)),
      dispatchers_(std::make_shared<DispatchersState>()) {
  methodMap_["getCoreVersion"] = MethodMetadata{
      0,
      [](Runtime& rt, TurboModule& self, const Value*, size_t) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        return String::createFromUtf8(rt, mod.bridge_->coreVersion());
      }};

  methodMap_["getDefaultSandboxRoot"] = MethodMetadata{
      0,
      [](Runtime& rt, TurboModule& self, const Value*, size_t) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        return String::createFromUtf8(rt, mod.resolvedSandboxRoot());
      }};

  methodMap_["hasNativeDownloader"] = MethodMetadata{
      0,
      [](Runtime&, TurboModule& self, const Value*, size_t) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        return Value(mod.bridge_->hasNativeDownloader());
      }};

  methodMap_["removeTempFile"] = MethodMetadata{
      1,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 1 || !args[0].isString()) {
          return Value(false);
        }
        return Value(mod.bridge_->removeTempFile(args[0].asString(rt).utf8(rt)));
      }};

  methodMap_["downloadToFile"] = MethodMetadata{
      4,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 4) {
          throw facebook::jsi::JSError(rt, "downloadToFile expects 4 arguments");
        }
        const std::string opId = args[0].asString(rt).utf8(rt);
        const std::string url = args[1].asString(rt).utf8(rt);
        const std::string destPath = args[2].asString(rt).utf8(rt);
        const std::string optionsJson = args[3].isString() ? args[3].asString(rt).utf8(rt) : "{}";
        auto bridge = mod.bridge_;
        auto dispatchers = mod.dispatchers_;
        auto invoker = mod.jsInvoker_;

        auto promiseCtor = rt.global().getPropertyAsFunction(rt, "Promise");
        return promiseCtor.callAsConstructor(
            rt,
            Function::createFromHostFunction(
                rt,
                facebook::jsi::PropNameID::forAscii(rt, "downloadExecutor"),
                2,
                [bridge, dispatchers, invoker, opId, url, destPath, optionsJson](
                    Runtime& innerRt,
                    const Value&,
                    const Value* pArgs,
                    size_t) -> Value {
                  auto resolve =
                      std::make_shared<Function>(pArgs[0].asObject(innerRt).asFunction(innerRt));
                  auto reject =
                      std::make_shared<Function>(pArgs[1].asObject(innerRt).asFunction(innerRt));
                  std::weak_ptr<DispatchersState> weakDispatchers = dispatchers;
                  bridge->downloadToFileAsync(
                      opId,
                      url,
                      destPath,
                      optionsJson,
                      [weakDispatchers, invoker, opId](const std::string& eventJson) {
                        auto d = weakDispatchers.lock();
                        if (!d || !invoker) {
                          return true;
                        }
                        std::shared_ptr<Function> cb;
                        {
                          std::lock_guard<std::mutex> lock(d->mutex);
                          if (d->disposed) {
                            return true;
                          }
                          cb = d->validationEventDispatcher;
                        }
                        if (cb) {
                          invoker->invokeAsync(
                              [weakDispatchers, cb, opId, eventJson](Runtime& jsRt) {
                                auto state = weakDispatchers.lock();
                                if (!state) {
                                  return;
                                }
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                                cb->call(
                                    jsRt,
                                    String::createFromUtf8(jsRt, opId),
                                    String::createFromUtf8(jsRt, eventJson));
                              });
                        }
                        return true;
                      },
                      [weakDispatchers, invoker, resolve, reject](JsonOutcome out) {
                        if (!invoker) {
                          return;
                        }
                        invoker->invokeAsync(
                            [weakDispatchers, resolve, reject, out = std::move(out)](Runtime& jsRt) {
                              auto state = weakDispatchers.lock();
                              if (!state) {
                                return;
                              }
                              {
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                              }
                              if (out.ok) {
                                resolve->call(jsRt, String::createFromUtf8(jsRt, out.json));
                              } else {
                                reject->call(jsRt, String::createFromUtf8(jsRt, out.json));
                              }
                            });
                      });
                  return Value::undefined();
                }));
      }};

  methodMap_["setHostCallDispatcher"] = MethodMetadata{
      1,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        std::lock_guard<std::mutex> lock(mod.dispatchers_->mutex);
        if (count >= 1 && args[0].isObject() && args[0].asObject(rt).isFunction(rt)) {
          mod.dispatchers_->hostCallDispatcher =
              std::make_shared<Function>(args[0].asObject(rt).asFunction(rt));
        } else {
          mod.dispatchers_->hostCallDispatcher.reset();
        }
        return Value::undefined();
      }};

  methodMap_["setValidationEventDispatcher"] = MethodMetadata{
      1,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        std::lock_guard<std::mutex> lock(mod.dispatchers_->mutex);
        if (count >= 1 && args[0].isObject() && args[0].asObject(rt).isFunction(rt)) {
          mod.dispatchers_->validationEventDispatcher =
              std::make_shared<Function>(args[0].asObject(rt).asFunction(rt));
        } else {
          mod.dispatchers_->validationEventDispatcher.reset();
        }
        return Value::undefined();
      }};

  methodMap_["registerHostFunction"] = MethodMetadata{
      1,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 1 || !args[0].isString()) {
          throw facebook::jsi::JSError(rt, "registerHostFunction expects specJson string");
        }
        auto res = mod.bridge_->registerHostFunction(args[0].asString(rt).utf8(rt));
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return Value::undefined();
      }};

  methodMap_["invalidateExtension"] = MethodMetadata{
      1,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count >= 1 && args[0].isString()) {
          mod.bridge_->invalidateExtension(args[0].asString(rt).utf8(rt));
        }
        return Value::undefined();
      }};

  methodMap_["abortOperation"] = MethodMetadata{
      1,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 1 || !args[0].isString()) {
          return Value(false);
        }
        return Value(mod.bridge_->abortOperation(args[0].asString(rt).utf8(rt)));
      }};

  methodMap_["resolveHostCall"] = MethodMetadata{
      3,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 3 || !args[0].isNumber() || !args[1].isNumber()) {
          return Value(false);
        }
        const auto callId = static_cast<uint64_t>(args[0].asNumber());
        const Codec codec = parseCodecValue(args[1].asNumber());
        const auto payload = readArrayBuffer(rt, args[2]);
        return Value(mod.bridge_->resolveHostCall(callId, codec, payload));
      }};

  methodMap_["rejectHostCall"] = MethodMetadata{
      2,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 2 || !args[0].isNumber() || !args[1].isString()) {
          return Value(false);
        }
        const auto callId = static_cast<uint64_t>(args[0].asNumber());
        return Value(mod.bridge_->rejectHostCall(callId, args[1].asString(rt).utf8(rt)));
      }};

  methodMap_["validateAndExtractFile"] = MethodMetadata{
      5,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 5) {
          throw facebook::jsi::JSError(rt, "validateAndExtractFile expects 5 arguments");
        }
        const std::string opId = args[0].asString(rt).utf8(rt);
        const std::string zipPath = args[1].asString(rt).utf8(rt);
        const std::string staging = args[2].asString(rt).utf8(rt);
        const std::string dest = args[3].asString(rt).utf8(rt);
        const std::string opts = args[4].asString(rt).utf8(rt);
        auto bridge = mod.bridge_;
        auto dispatchers = mod.dispatchers_;
        auto invoker = mod.jsInvoker_;

        auto promiseCtor = rt.global().getPropertyAsFunction(rt, "Promise");
        return promiseCtor.callAsConstructor(
            rt,
            Function::createFromHostFunction(
                rt,
                facebook::jsi::PropNameID::forAscii(rt, "validateExecutor"),
                2,
                [bridge, dispatchers, invoker, opId, zipPath, staging, dest, opts](
                    Runtime& innerRt,
                    const Value&,
                    const Value* pArgs,
                    size_t) -> Value {
                  auto resolve =
                      std::make_shared<Function>(pArgs[0].asObject(innerRt).asFunction(innerRt));
                  auto reject =
                      std::make_shared<Function>(pArgs[1].asObject(innerRt).asFunction(innerRt));
                  std::weak_ptr<DispatchersState> weakDispatchers = dispatchers;
                  bridge->validateAndExtractFileAsync(
                      opId,
                      zipPath,
                      staging,
                      dest,
                      opts,
                      [weakDispatchers, invoker, opId](const std::string& eventJson) {
                        auto d = weakDispatchers.lock();
                        if (!d || !invoker) {
                          return true;
                        }
                        std::shared_ptr<Function> cb;
                        {
                          std::lock_guard<std::mutex> lock(d->mutex);
                          if (d->disposed) {
                            return true;
                          }
                          cb = d->validationEventDispatcher;
                        }
                        if (cb) {
                          invoker->invokeAsync(
                              [weakDispatchers, cb, opId, eventJson](Runtime& jsRt) {
                                auto state = weakDispatchers.lock();
                                if (!state) {
                                  return;
                                }
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                                cb->call(
                                    jsRt,
                                    String::createFromUtf8(jsRt, opId),
                                    String::createFromUtf8(jsRt, eventJson));
                              });
                        }
                        return true;
                      },
                      [weakDispatchers, invoker, resolve, reject](JsonOutcome out) {
                        if (!invoker) {
                          return;
                        }
                        invoker->invokeAsync(
                            [weakDispatchers, resolve, reject, out = std::move(out)](Runtime& jsRt) {
                              auto state = weakDispatchers.lock();
                              if (!state) {
                                return;
                              }
                              {
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                              }
                              if (out.ok) {
                                resolve->call(jsRt, String::createFromUtf8(jsRt, out.json));
                              } else {
                                reject->call(jsRt, String::createFromUtf8(jsRt, out.json));
                              }
                            });
                      });
                  return Value::undefined();
                }));
      }};

  methodMap_["validateAndExtractBytes"] = MethodMetadata{
      5,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 5) {
          throw facebook::jsi::JSError(rt, "validateAndExtractBytes expects 5 arguments");
        }
        const std::string opId = args[0].asString(rt).utf8(rt);
        const auto zipBytes = readArrayBuffer(rt, args[1]);
        const std::string staging = args[2].asString(rt).utf8(rt);
        const std::string dest = args[3].asString(rt).utf8(rt);
        const std::string opts = args[4].asString(rt).utf8(rt);
        auto bridge = mod.bridge_;
        auto dispatchers = mod.dispatchers_;
        auto invoker = mod.jsInvoker_;

        auto promiseCtor = rt.global().getPropertyAsFunction(rt, "Promise");
        return promiseCtor.callAsConstructor(
            rt,
            Function::createFromHostFunction(
                rt,
                facebook::jsi::PropNameID::forAscii(rt, "validateBytesExecutor"),
                2,
                [bridge, dispatchers, invoker, opId, zipBytes, staging, dest, opts](
                    Runtime& innerRt,
                    const Value&,
                    const Value* pArgs,
                    size_t) -> Value {
                  auto resolve =
                      std::make_shared<Function>(pArgs[0].asObject(innerRt).asFunction(innerRt));
                  auto reject =
                      std::make_shared<Function>(pArgs[1].asObject(innerRt).asFunction(innerRt));
                  std::weak_ptr<DispatchersState> weakDispatchers = dispatchers;
                  bridge->validateAndExtractBytesAsync(
                      opId,
                      zipBytes,
                      staging,
                      dest,
                      opts,
                      [weakDispatchers, invoker, opId](const std::string& eventJson) {
                        auto d = weakDispatchers.lock();
                        if (!d || !invoker) {
                          return true;
                        }
                        std::shared_ptr<Function> cb;
                        {
                          std::lock_guard<std::mutex> lock(d->mutex);
                          if (d->disposed) {
                            return true;
                          }
                          cb = d->validationEventDispatcher;
                        }
                        if (cb) {
                          invoker->invokeAsync(
                              [weakDispatchers, cb, opId, eventJson](Runtime& jsRt) {
                                auto state = weakDispatchers.lock();
                                if (!state) {
                                  return;
                                }
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                                cb->call(
                                    jsRt,
                                    String::createFromUtf8(jsRt, opId),
                                    String::createFromUtf8(jsRt, eventJson));
                              });
                        }
                        return true;
                      },
                      [weakDispatchers, invoker, resolve, reject](JsonOutcome out) {
                        if (!invoker) {
                          return;
                        }
                        invoker->invokeAsync(
                            [weakDispatchers, resolve, reject, out = std::move(out)](Runtime& jsRt) {
                              auto state = weakDispatchers.lock();
                              if (!state) {
                                return;
                              }
                              {
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                              }
                              if (out.ok) {
                                resolve->call(jsRt, String::createFromUtf8(jsRt, out.json));
                              } else {
                                reject->call(jsRt, String::createFromUtf8(jsRt, out.json));
                              }
                            });
                      });
                  return Value::undefined();
                }));
      }};

  methodMap_["storageCommitStaged"] = MethodMetadata{
      4,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 4) {
          throw facebook::jsi::JSError(rt, "storageCommitStaged expects 4 arguments");
        }
        auto res = mod.bridge_->storageCommitStaged(
            args[0].asString(rt).utf8(rt),
            args[1].asString(rt).utf8(rt),
            args[2].asString(rt).utf8(rt),
            args[3].isString() ? args[3].asString(rt).utf8(rt) : "");
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return String::createFromUtf8(rt, res.json);
      }};

  methodMap_["storageCleanupStaged"] = MethodMetadata{
      2,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 2) {
          throw facebook::jsi::JSError(rt, "storageCleanupStaged expects 2 arguments");
        }
        auto res = mod.bridge_->storageCleanupStaged(
            args[0].asString(rt).utf8(rt),
            args[1].asString(rt).utf8(rt));
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return Value::undefined();
      }};

  methodMap_["invokeBytes"] = MethodMetadata{
      5,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 5) {
          throw facebook::jsi::JSError(rt, "invokeBytes expects 5 arguments");
        }
        const std::string opId = args[0].asString(rt).utf8(rt);
        const std::string keyJson = args[1].asString(rt).utf8(rt);
        const auto wasmBytes = readArrayBuffer(rt, args[2]);
        const std::string reqJson = args[3].asString(rt).utf8(rt);
        const auto payload = readArrayBuffer(rt, args[4]);
        auto bridge = mod.bridge_;
        auto dispatchers = mod.dispatchers_;
        auto invoker = mod.jsInvoker_;

        auto promiseCtor = rt.global().getPropertyAsFunction(rt, "Promise");
        return promiseCtor.callAsConstructor(
            rt,
            Function::createFromHostFunction(
                rt,
                facebook::jsi::PropNameID::forAscii(rt, "invokeExecutor"),
                2,
                [bridge, dispatchers, invoker, opId, keyJson, wasmBytes, reqJson, payload](
                    Runtime& innerRt,
                    const Value&,
                    const Value* pArgs,
                    size_t) -> Value {
                  auto resolve =
                      std::make_shared<Function>(pArgs[0].asObject(innerRt).asFunction(innerRt));
                  auto reject =
                      std::make_shared<Function>(pArgs[1].asObject(innerRt).asFunction(innerRt));
                  std::weak_ptr<DispatchersState> weakDispatchers = dispatchers;
                  std::weak_ptr<RnxExtendedBridge> weakBridge = bridge;
                  bridge->invokeBytesAsync(
                      opId,
                      keyJson,
                      wasmBytes,
                      reqJson,
                      payload,
                      [weakDispatchers, weakBridge, invoker](
                          uint64_t callId,
                          const std::string& metaJson,
                          std::vector<uint8_t> callPayload) {
                        auto d = weakDispatchers.lock();
                        std::shared_ptr<Function> cb;
                        bool disposed = true;
                        if (d) {
                          std::lock_guard<std::mutex> lock(d->mutex);
                          disposed = d->disposed;
                          if (!disposed) {
                            cb = d->hostCallDispatcher;
                          }
                        }
                        if (!d || disposed || !cb || !invoker) {
                          if (auto b = weakBridge.lock()) {
                            b->rejectHostCall(
                                callId,
                                R"({"code":"HOST_FUNCTION_ERROR","message":"No JS host call dispatcher registered"})");
                          }
                          return;
                        }
                        invoker->invokeAsync(
                            [weakDispatchers, cb, callId, metaJson,
                             callPayload = std::move(callPayload)](Runtime& jsRt) {
                              auto state = weakDispatchers.lock();
                              if (!state) {
                                return;
                              }
                              std::lock_guard<std::mutex> lock(state->mutex);
                              if (state->disposed) {
                                return;
                              }
                              cb->call(
                                  jsRt,
                                  Value(static_cast<double>(callId)),
                                  String::createFromUtf8(jsRt, metaJson),
                                  makeArrayBuffer(jsRt, callPayload));
                            });
                      },
                      [weakDispatchers, invoker, resolve, reject](InvokeOutcome out) {
                        if (!invoker) {
                          return;
                        }
                        invoker->invokeAsync(
                            [weakDispatchers, resolve, reject, out = std::move(out)](Runtime& jsRt) {
                              auto state = weakDispatchers.lock();
                              if (!state) {
                                return;
                              }
                              {
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                              }
                              if (out.ok) {
                                Object resultObj(jsRt);
                                resultObj.setProperty(
                                    jsRt,
                                    "codec",
                                    Value(static_cast<double>(static_cast<uint8_t>(out.codec))));
                                resultObj.setProperty(
                                    jsRt,
                                    "payload",
                                    makeArrayBuffer(jsRt, out.payload));
                                resultObj.setProperty(
                                    jsRt,
                                    "metaJson",
                                    String::createFromUtf8(jsRt, out.metaJson));
                                resolve->call(jsRt, resultObj);
                              } else {
                                reject->call(jsRt, String::createFromUtf8(jsRt, out.errorJson));
                              }
                            });
                      });
                  return Value::undefined();
                }));
      }};

  methodMap_["storageInstallFromFile"] = MethodMetadata{
      5,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 5) {
          throw facebook::jsi::JSError(rt, "storageInstallFromFile expects 5 arguments");
        }
        const std::string opId = args[0].asString(rt).utf8(rt);
        const std::string sandbox = args[1].asString(rt).utf8(rt);
        const std::string zipPath = args[2].asString(rt).utf8(rt);
        const std::string opts = args[3].asString(rt).utf8(rt);
        const std::string source = args[4].isString() ? args[4].asString(rt).utf8(rt) : "";
        auto bridge = mod.bridge_;
        auto dispatchers = mod.dispatchers_;
        auto invoker = mod.jsInvoker_;

        auto promiseCtor = rt.global().getPropertyAsFunction(rt, "Promise");
        return promiseCtor.callAsConstructor(
            rt,
            Function::createFromHostFunction(
                rt,
                facebook::jsi::PropNameID::forAscii(rt, "installExecutor"),
                2,
                [bridge, dispatchers, invoker, opId, sandbox, zipPath, opts, source](
                    Runtime& innerRt,
                    const Value&,
                    const Value* pArgs,
                    size_t) -> Value {
                  auto resolve =
                      std::make_shared<Function>(pArgs[0].asObject(innerRt).asFunction(innerRt));
                  auto reject =
                      std::make_shared<Function>(pArgs[1].asObject(innerRt).asFunction(innerRt));
                  std::weak_ptr<DispatchersState> weakDispatchers = dispatchers;
                  bridge->storageInstallFromFileAsync(
                      opId,
                      sandbox,
                      zipPath,
                      opts,
                      source,
                      [weakDispatchers, invoker, opId](const std::string& eventJson) {
                        auto d = weakDispatchers.lock();
                        if (!d || !invoker) {
                          return true;
                        }
                        std::shared_ptr<Function> cb;
                        {
                          std::lock_guard<std::mutex> lock(d->mutex);
                          if (d->disposed) {
                            return true;
                          }
                          cb = d->validationEventDispatcher;
                        }
                        if (cb) {
                          invoker->invokeAsync(
                              [weakDispatchers, cb, opId, eventJson](Runtime& jsRt) {
                                auto state = weakDispatchers.lock();
                                if (!state) {
                                  return;
                                }
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                                cb->call(
                                    jsRt,
                                    String::createFromUtf8(jsRt, opId),
                                    String::createFromUtf8(jsRt, eventJson));
                              });
                        }
                        return true;
                      },
                      [weakDispatchers, invoker, resolve, reject](JsonOutcome out) {
                        if (!invoker) {
                          return;
                        }
                        invoker->invokeAsync(
                            [weakDispatchers, resolve, reject, out = std::move(out)](Runtime& jsRt) {
                              auto state = weakDispatchers.lock();
                              if (!state) {
                                return;
                              }
                              {
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                              }
                              if (out.ok) {
                                resolve->call(jsRt, String::createFromUtf8(jsRt, out.json));
                              } else {
                                reject->call(jsRt, String::createFromUtf8(jsRt, out.json));
                              }
                            });
                      });
                  return Value::undefined();
                }));
      }};

  methodMap_["storageList"] = MethodMetadata{
      1,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        const std::string sandbox =
            count >= 1 ? args[0].asString(rt).utf8(rt) : mod.resolvedSandboxRoot();
        auto res = mod.bridge_->storageList(sandbox);
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return String::createFromUtf8(rt, res.json);
      }};

  methodMap_["storageGet"] = MethodMetadata{
      2,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 2) {
          throw facebook::jsi::JSError(rt, "storageGet expects 2 arguments");
        }
        auto res = mod.bridge_->storageGet(
            args[0].asString(rt).utf8(rt),
            args[1].asString(rt).utf8(rt));
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return String::createFromUtf8(rt, res.json);
      }};

  methodMap_["storageSetEnabled"] = MethodMetadata{
      3,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 3) {
          throw facebook::jsi::JSError(rt, "storageSetEnabled expects 3 arguments");
        }
        auto res = mod.bridge_->storageSetEnabled(
            args[0].asString(rt).utf8(rt),
            args[1].asString(rt).utf8(rt),
            args[2].asBool());
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return String::createFromUtf8(rt, res.json);
      }};

  methodMap_["storageVerifyExtension"] = MethodMetadata{
      3,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 3) {
          throw facebook::jsi::JSError(rt, "storageVerifyExtension expects 3 arguments");
        }
        auto res = mod.bridge_->storageVerifyExtension(
            args[0].asString(rt).utf8(rt),
            args[1].asString(rt).utf8(rt),
            args[2].asString(rt).utf8(rt));
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return Value::undefined();
      }};

  methodMap_["storageGetAssetUri"] = MethodMetadata{
      4,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 4) {
          throw facebook::jsi::JSError(rt, "storageGetAssetUri expects 4 arguments");
        }
        auto res = mod.bridge_->storageGetAssetUri(
            args[0].asString(rt).utf8(rt),
            args[1].asString(rt).utf8(rt),
            args[2].asString(rt).utf8(rt),
            args[3].asString(rt).utf8(rt));
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return String::createFromUtf8(rt, res.json);
      }};

  methodMap_["storageReadFile"] = MethodMetadata{
      5,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 5) {
          throw facebook::jsi::JSError(rt, "storageReadFile expects 5 arguments");
        }
        auto res = mod.bridge_->storageReadFile(
            args[0].asString(rt).utf8(rt),
            args[1].asString(rt).utf8(rt),
            args[2].asString(rt).utf8(rt),
            args[3].asString(rt).utf8(rt),
            args[4].asString(rt).utf8(rt));
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.errorJson);
        }
        return makeArrayBuffer(rt, res.bytes);
      }};

  methodMap_["storageUninstall"] = MethodMetadata{
      2,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 2) {
          throw facebook::jsi::JSError(rt, "storageUninstall expects 2 arguments");
        }
        auto res = mod.bridge_->storageUninstall(
            args[0].asString(rt).utf8(rt),
            args[1].asString(rt).utf8(rt));
        if (!res.ok) {
          throw facebook::jsi::JSError(rt, res.json);
        }
        return Value::undefined();
      }};

  methodMap_["invokeInstalled"] = MethodMetadata{
      6,
      [](Runtime& rt, TurboModule& self, const Value* args, size_t count) -> Value {
        auto& mod = static_cast<RnxExtendedTurboModule&>(self);
        if (count < 6) {
          throw facebook::jsi::JSError(rt, "invokeInstalled expects 6 arguments");
        }
        const std::string opId = args[0].asString(rt).utf8(rt);
        const std::string sandbox = args[1].asString(rt).utf8(rt);
        const std::string extId = args[2].asString(rt).utf8(rt);
        const std::string fnName = args[3].asString(rt).utf8(rt);
        const std::string reqJson = args[4].asString(rt).utf8(rt);
        const auto payload = readArrayBuffer(rt, args[5]);
        auto bridge = mod.bridge_;
        auto dispatchers = mod.dispatchers_;
        auto invoker = mod.jsInvoker_;

        auto promiseCtor = rt.global().getPropertyAsFunction(rt, "Promise");
        return promiseCtor.callAsConstructor(
            rt,
            Function::createFromHostFunction(
                rt,
                facebook::jsi::PropNameID::forAscii(rt, "invokeInstalledExecutor"),
                2,
                [bridge, dispatchers, invoker, opId, sandbox, extId, fnName, reqJson, payload](
                    Runtime& innerRt,
                    const Value&,
                    const Value* pArgs,
                    size_t) -> Value {
                  auto resolve =
                      std::make_shared<Function>(pArgs[0].asObject(innerRt).asFunction(innerRt));
                  auto reject =
                      std::make_shared<Function>(pArgs[1].asObject(innerRt).asFunction(innerRt));
                  std::weak_ptr<DispatchersState> weakDispatchers = dispatchers;
                  std::weak_ptr<RnxExtendedBridge> weakBridge = bridge;
                  bridge->invokeInstalledAsync(
                      opId,
                      sandbox,
                      extId,
                      fnName,
                      reqJson,
                      payload,
                      [weakDispatchers, weakBridge, invoker](
                          uint64_t callId,
                          const std::string& metaJson,
                          std::vector<uint8_t> callPayload) {
                        auto d = weakDispatchers.lock();
                        std::shared_ptr<Function> cb;
                        bool disposed = true;
                        if (d) {
                          std::lock_guard<std::mutex> lock(d->mutex);
                          disposed = d->disposed;
                          if (!disposed) {
                            cb = d->hostCallDispatcher;
                          }
                        }
                        if (!d || disposed || !cb || !invoker) {
                          if (auto b = weakBridge.lock()) {
                            b->rejectHostCall(
                                callId,
                                R"({"code":"HOST_FUNCTION_ERROR","message":"No JS host call dispatcher registered"})");
                          }
                          return;
                        }
                        invoker->invokeAsync(
                            [weakDispatchers, cb, callId, metaJson,
                             callPayload = std::move(callPayload)](Runtime& jsRt) {
                              auto state = weakDispatchers.lock();
                              if (!state) {
                                return;
                              }
                              std::lock_guard<std::mutex> lock(state->mutex);
                              if (state->disposed) {
                                return;
                              }
                              cb->call(
                                  jsRt,
                                  Value(static_cast<double>(callId)),
                                  String::createFromUtf8(jsRt, metaJson),
                                  makeArrayBuffer(jsRt, callPayload));
                            });
                      },
                      [weakDispatchers, invoker, resolve, reject](InvokeOutcome out) {
                        if (!invoker) {
                          return;
                        }
                        invoker->invokeAsync(
                            [weakDispatchers, resolve, reject, out = std::move(out)](Runtime& jsRt) {
                              auto state = weakDispatchers.lock();
                              if (!state) {
                                return;
                              }
                              {
                                std::lock_guard<std::mutex> lock(state->mutex);
                                if (state->disposed) {
                                  return;
                                }
                              }
                              if (out.ok) {
                                Object resultObj(jsRt);
                                resultObj.setProperty(
                                    jsRt,
                                    "codec",
                                    Value(static_cast<double>(static_cast<uint8_t>(out.codec))));
                                resultObj.setProperty(
                                    jsRt,
                                    "payload",
                                    makeArrayBuffer(jsRt, out.payload));
                                resultObj.setProperty(
                                    jsRt,
                                    "metaJson",
                                    String::createFromUtf8(jsRt, out.metaJson));
                                resolve->call(jsRt, resultObj);
                              } else {
                                reject->call(jsRt, String::createFromUtf8(jsRt, out.errorJson));
                              }
                            });
                      });
                  return Value::undefined();
                }));
      }};
}

#endif // RNX_HAS_RN_TURBOMODULE

} // namespace rnx

#if defined(__ANDROID__) && RNX_HAS_RN_TURBOMODULE
#include <jni.h>

extern "C" JNIEXPORT void JNICALL
Java_com_rnxextended_RnxExtendedPackage_nativeSetDefaultSandboxRoot(
    JNIEnv* env,
    jclass,
    jstring path) {
  if (path == nullptr) {
    return;
  }
  const char* utf = env->GetStringUTFChars(path, nullptr);
  if (utf != nullptr) {
    rnx::setDefaultSandboxRoot(std::string(utf));
    env->ReleaseStringUTFChars(path, utf);
  }
}
#endif
