require "json"

package = JSON.parse(File.read(File.join(__dir__, "package.json")))

Pod::Spec.new do |s|
  s.name         = "react-native-extended"
  s.version      = package["version"]
  s.summary      = "Cross-platform sandboxed ZIP and WASM extensions for React Native"
  s.license      = package["license"]
  s.homepage     = "https://ismacortgtz.github.io/react-native-extended/"
  s.authors      = "IsmaCortGtz"
  s.platforms    = { :ios => "15.1" }
  s.source       = { :git => "https://github.com/IsmaCortGtz/react-native-extended.git", :tag => "v#{s.version}" }

  s.source_files = "ios/**/*.{h,m,mm}", "cpp/*.{h,cpp}"
  s.public_header_files = "ios/**/*.h", "cpp/*.h", "cpp/include/*.h"
  s.vendored_frameworks = "ios/Frameworks/RnxFfi.xcframework"

  s.pod_target_xcconfig = {
    "CLANG_CXX_LANGUAGE_STANDARD" => "c++17",
    "OTHER_CPLUSPLUSFLAGS" => "$(inherited) -DRNX_REACT_NATIVE_JSI=1",
    "HEADER_SEARCH_PATHS" => "\"$(PODS_TARGET_SRCROOT)/cpp\" \"$(PODS_TARGET_SRCROOT)/cpp/include\"",
  }

  if ENV["RCT_NEW_ARCH_ENABLED"] != "1"
    raise "react-native-extended requires React Native New Architecture (>= 0.76). Set RCT_NEW_ARCH_ENABLED=1."
  end

  install_modules_dependencies(s)
end
