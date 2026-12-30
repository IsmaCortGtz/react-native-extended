#import "RnxExtendedModuleProvider.h"

#import "RnxIosDownloader.h"
#import "../cpp/RnxExtendedTurboModule.h"

#if __has_include(<ReactCommon/CxxTurboModuleUtils.h>)
#import <ReactCommon/CxxTurboModuleUtils.h>
#define RNX_HAS_CXX_TURBOMODULE_UTILS 1
#else
#define RNX_HAS_CXX_TURBOMODULE_UTILS 0
#endif

@implementation RnxExtendedModuleProvider

#if RNX_HAS_CXX_TURBOMODULE_UTILS
+ (void)load {
  facebook::react::registerCxxModuleToGlobalModuleMap(
      std::string(rnx::RnxExtendedTurboModule::kModuleName),
      [](std::shared_ptr<facebook::react::CallInvoker> jsInvoker) {
        return [RnxExtendedModuleProvider createTurboModuleWithJSInvoker:std::move(jsInvoker)];
      });
}
#endif

+ (NSString *)defaultSandboxRoot {
  NSArray<NSString *> *paths = NSSearchPathForDirectoriesInDomains(
      NSApplicationSupportDirectory, NSUserDomainMask, YES);
  NSString *base = paths.firstObject ?: NSTemporaryDirectory();
  NSString *root = [base stringByAppendingPathComponent:@"react-native-extended"];
  NSFileManager *fm = [NSFileManager defaultManager];
  if (![fm fileExistsAtPath:root]) {
    [fm createDirectoryAtPath:root withIntermediateDirectories:YES attributes:nil error:nil];
  }
  rnx::setDefaultSandboxRoot(std::string(root.UTF8String));
  return root;
}

+ (std::shared_ptr<facebook::react::TurboModule>)
    createTurboModuleWithJSInvoker:(std::shared_ptr<facebook::react::CallInvoker>)jsInvoker {
  rnx::registerIosPlatformDownloader();
  NSString *sandbox = [self defaultSandboxRoot];
  return std::make_shared<rnx::RnxExtendedTurboModule>(
      std::move(jsInvoker),
      std::string(sandbox.UTF8String));
}

@end
