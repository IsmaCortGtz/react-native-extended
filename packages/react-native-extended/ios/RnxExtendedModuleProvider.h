#import <Foundation/Foundation.h>

#ifdef __cplusplus
#import <memory>
#import <ReactCommon/CallInvoker.h>
#import <ReactCommon/TurboModule.h>
#endif

NS_ASSUME_NONNULL_BEGIN

@interface RnxExtendedModuleProvider : NSObject

+ (NSString *)defaultSandboxRoot;

#ifdef __cplusplus
+ (std::shared_ptr<facebook::react::TurboModule>)
    createTurboModuleWithJSInvoker:(std::shared_ptr<facebook::react::CallInvoker>)jsInvoker;
#endif

@end

NS_ASSUME_NONNULL_END
