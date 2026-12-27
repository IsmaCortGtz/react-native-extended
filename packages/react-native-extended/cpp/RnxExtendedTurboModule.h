#pragma once

#include "RnxExtendedBridge.h"

#include <memory>
#include <mutex>
#include <string>

#if defined(RNX_REACT_NATIVE_JSI) || \
    (__has_include(<ReactCommon/TurboModule.h>) && __has_include(<jsi/jsi.h>))
#define RNX_HAS_RN_TURBOMODULE 1
#include <ReactCommon/CallInvoker.h>
#include <ReactCommon/TurboModule.h>
#include <jsi/jsi.h>
#else
#define RNX_HAS_RN_TURBOMODULE 0
#endif

namespace rnx {

/** Sets the OS private sandbox directory supplied by Android/iOS host initialization. */
void setDefaultSandboxRoot(const std::string& path);

/** Returns the OS private sandbox directory configured by the native platform layer. */
std::string getDefaultSandboxRoot();

#if RNX_HAS_RN_TURBOMODULE

/**
 * React Native New Architecture (>= 0.76) CxxTurboModule bridging JSI <-> RnxExtendedBridge
 * <-> `rnx_ffi.h`. All validation and WASM execution runs on Rust worker threads; callbacks
 * and Promise resolutions are marshaled back onto the JS thread exclusively via `CallInvoker`.
 */
class RnxExtendedTurboModule : public facebook::react::TurboModule {
 public:
  static constexpr const char* kModuleName = "RnxExtended";

  explicit RnxExtendedTurboModule(
      std::shared_ptr<facebook::react::CallInvoker> jsInvoker,
      std::string sandboxRoot = getDefaultSandboxRoot());

  ~RnxExtendedTurboModule() override;

 private:
  struct DispatchersState {
    std::mutex mutex;
    std::shared_ptr<facebook::jsi::Function> hostCallDispatcher;
    std::shared_ptr<facebook::jsi::Function> validationEventDispatcher;
    bool disposed = false;
  };

  std::shared_ptr<RnxExtendedBridge> bridge_;
  std::string sandboxRoot_;
  std::shared_ptr<DispatchersState> dispatchers_;

  std::string resolvedSandboxRoot() const;

  static facebook::jsi::ArrayBuffer makeArrayBuffer(
      facebook::jsi::Runtime& rt,
      const std::vector<uint8_t>& bytes);
  static std::vector<uint8_t> readArrayBuffer(
      facebook::jsi::Runtime& rt,
      const facebook::jsi::Value& value);
};

#endif // RNX_HAS_RN_TURBOMODULE

} // namespace rnx

#if RNX_HAS_RN_TURBOMODULE
namespace facebook::react {
using RnxExtendedTurboModule = ::rnx::RnxExtendedTurboModule;
} // namespace facebook::react
#endif // RNX_HAS_RN_TURBOMODULE
