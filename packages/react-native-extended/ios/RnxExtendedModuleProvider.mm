#import "RnxExtendedModuleProvider.h"

#import "../cpp/RnxExtendedTurboModule.h"

@implementation RnxExtendedModuleProvider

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
  NSString *sandbox = [self defaultSandboxRoot];
  return std::make_shared<rnx::RnxExtendedTurboModule>(
      std::move(jsInvoker),
      std::string(sandbox.UTF8String));
}

@end
