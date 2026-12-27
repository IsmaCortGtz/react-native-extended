#pragma once

#if defined(__ANDROID__) || __has_include(<ReactCommon/JavaTurboModule.h>)
#include <ReactCommon/JavaTurboModule.h>
#include <memory>
#include <string>

namespace facebook::react {

inline std::shared_ptr<TurboModule> RnxExtendedSpec_ModuleProvider(
    const std::string&,
    const JavaTurboModule::InitParams&) {
  return nullptr;
}

} // namespace facebook::react
#endif
