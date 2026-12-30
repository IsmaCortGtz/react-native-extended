#import "RnxIosDownloader.h"

#import "../cpp/RnxNativeDownloader.h"

#import <Foundation/Foundation.h>

@interface RnxStreamingDownloadDelegate : NSObject <NSURLSessionDataDelegate>

@property(nonatomic, strong) NSString *destPath;
@property(nonatomic, strong) NSOutputStream *outputStream;
@property(nonatomic, assign) uint64_t maxBytes;
@property(nonatomic, assign) uint64_t bytesWritten;
@property(nonatomic, assign) int64_t totalBytes;
@property(nonatomic, assign) NSInteger statusCode;
@property(nonatomic, assign) BOOL finished;
@property(nonatomic, assign) BOOL failed;
@property(nonatomic, assign) BOOL aborted;
@property(nonatomic, copy) NSString *errorCode;
@property(nonatomic, copy) NSString *errorMessage;
@property(nonatomic, assign) BOOL retryable;
@property(nonatomic, strong) dispatch_semaphore_t semaphore;
@property(nonatomic, assign) const rnx::DownloadProgressCallback *progressCallback;

- (instancetype)initWithDestPath:(NSString *)destPath
                        maxBytes:(uint64_t)maxBytes
                progressCallback:(const rnx::DownloadProgressCallback *)progressCallback;

@end

@implementation RnxStreamingDownloadDelegate

- (instancetype)initWithDestPath:(NSString *)destPath
                        maxBytes:(uint64_t)maxBytes
                progressCallback:(const rnx::DownloadProgressCallback *)progressCallback {
  if ((self = [super init])) {
    _destPath = destPath;
    _maxBytes = maxBytes;
    _bytesWritten = 0;
    _totalBytes = -1;
    _statusCode = 0;
    _semaphore = dispatch_semaphore_create(0);
    _progressCallback = progressCallback;
  }
  return self;
}

- (void)closeStream {
  if (self.outputStream) {
    [self.outputStream close];
    self.outputStream = nil;
  }
}

- (void)failWithCode:(NSString *)code
             message:(NSString *)message
           retryable:(BOOL)retryable
                task:(NSURLSessionTask *)task {
  if (!self.failed) {
    self.failed = YES;
    self.errorCode = code;
    self.errorMessage = message;
    self.retryable = retryable;
  }
  [self closeStream];
  [task cancel];
}

- (void)URLSession:(NSURLSession *)session
          dataTask:(NSURLSessionDataTask *)dataTask
didReceiveResponse:(NSURLResponse *)response
 completionHandler:(void (^)(NSURLSessionResponseDisposition))completionHandler {
  if ([response isKindOfClass:[NSHTTPURLResponse class]]) {
    NSHTTPURLResponse *http = (NSHTTPURLResponse *)response;
    self.statusCode = http.statusCode;
    if (http.statusCode < 200 || http.statusCode >= 300) {
      self.failed = YES;
      self.errorCode = @"RNX_E_NETWORK";
      self.errorMessage = [NSString stringWithFormat:@"HTTP %ld fetching archive", (long)http.statusCode];
      self.retryable = http.statusCode >= 500 || http.statusCode == 429;
      completionHandler(NSURLSessionResponseCancel);
      return;
    }
    if (http.expectedContentLength > 0) {
      self.totalBytes = http.expectedContentLength;
      if (self.maxBytes > 0 && (uint64_t)http.expectedContentLength > self.maxBytes) {
        self.failed = YES;
        self.errorCode = @"RNX_E_LIMIT_EXCEEDED";
        self.errorMessage = [NSString stringWithFormat:
            @"Declared Content-Length (%lld) exceeds maxBytes (%llu)",
            (long long)http.expectedContentLength,
            (unsigned long long)self.maxBytes];
        self.retryable = NO;
        completionHandler(NSURLSessionResponseCancel);
        return;
      }
    }
  }

  NSString *parentDir = [self.destPath stringByDeletingLastPathComponent];
  NSFileManager *fm = [NSFileManager defaultManager];
  NSError *dirErr = nil;
  if (![fm fileExistsAtPath:parentDir]) {
    if (![fm createDirectoryAtPath:parentDir withIntermediateDirectories:YES attributes:nil error:&dirErr]) {
      self.failed = YES;
      self.errorCode = @"RNX_E_IO";
      self.errorMessage = dirErr.localizedDescription ?: @"Failed to create download directory";
      self.retryable = NO;
      completionHandler(NSURLSessionResponseCancel);
      return;
    }
  }

  self.outputStream = [NSOutputStream outputStreamToFileAtPath:self.destPath append:NO];
  [self.outputStream open];
  if (self.outputStream.streamStatus == NSStreamStatusError) {
    self.failed = YES;
    self.errorCode = @"RNX_E_IO";
    self.errorMessage = self.outputStream.streamError.localizedDescription ?: @"Failed to open temp file";
    self.retryable = NO;
    [self closeStream];
    completionHandler(NSURLSessionResponseCancel);
    return;
  }

  completionHandler(NSURLSessionResponseAllow);
}

- (void)URLSession:(NSURLSession *)session
          dataTask:(NSURLSessionDataTask *)dataTask
    didReceiveData:(NSData *)data {
  if (self.failed || self.aborted || data.length == 0) {
    return;
  }

  const uint8_t *bytes = (const uint8_t *)data.bytes;
  NSUInteger remaining = data.length;
  NSUInteger offset = 0;

  while (remaining > 0) {
    if (self.maxBytes > 0 && self.bytesWritten + remaining > self.maxBytes) {
      [self failWithCode:@"RNX_E_LIMIT_EXCEEDED"
                 message:[NSString stringWithFormat:
                     @"Streamed download exceeded limit (%llu bytes)",
                     (unsigned long long)self.maxBytes]
               retryable:NO
                    task:dataTask];
      return;
    }

    NSInteger written = [self.outputStream write:(bytes + offset) maxLength:remaining];
    if (written <= 0) {
      [self failWithCode:@"RNX_E_IO"
                 message:self.outputStream.streamError.localizedDescription ?: @"Write error during download"
               retryable:NO
                    task:dataTask];
      return;
    }
    offset += (NSUInteger)written;
    remaining -= (NSUInteger)written;
    self.bytesWritten += (uint64_t)written;
  }

  if (self.progressCallback && *(self.progressCallback)) {
    if (!(*(self.progressCallback))(self.bytesWritten, self.totalBytes)) {
      self.aborted = YES;
      [self failWithCode:@"RNX_E_ABORTED"
                 message:@"Download aborted by caller"
               retryable:NO
                    task:dataTask];
    }
  }
}

- (void)URLSession:(NSURLSession *)session
              task:(NSURLSessionTask *)task
didCompleteWithError:(NSError *)error {
  [self closeStream];
  if (!self.failed && error != nil) {
    if (error.code == NSURLErrorCancelled) {
      self.aborted = YES;
      self.failed = YES;
      self.errorCode = @"RNX_E_ABORTED";
      self.errorMessage = @"Download aborted";
      self.retryable = NO;
    } else {
      self.failed = YES;
      self.errorCode = (error.code == NSURLErrorTimedOut) ? @"RNX_E_TIMEOUT" : @"RNX_E_NETWORK";
      self.errorMessage = error.localizedDescription ?: @"NSURLSession download failed";
      self.retryable = YES;
    }
  }
  self.finished = YES;
  dispatch_semaphore_signal(self.semaphore);
}

@end

namespace rnx {

void registerIosPlatformDownloader() {
  setPlatformDownloader(
      [](const DownloadRequest& req, const DownloadProgressCallback& onProgress) -> DownloadResult {
        @autoreleasepool {
          DownloadResult result;
          NSString *urlString = [NSString stringWithUTF8String:req.url.c_str()];
          NSURL *url = [NSURL URLWithString:urlString];
          if (!url) {
            result.ok = false;
            result.errorJson = formatDownloadErrorJson("RNX_E_INVALID_ARGUMENT", "Invalid download URL");
            return result;
          }

          NSString *rawPath = [NSString stringWithUTF8String:req.destPath.c_str()];
          if ([rawPath hasPrefix:@"file://"]) {
            rawPath = [rawPath substringFromIndex:7];
          }

          NSMutableURLRequest *urlRequest =
              [NSMutableURLRequest requestWithURL:url
                                      cachePolicy:NSURLRequestReloadIgnoringLocalCacheData
                                  timeoutInterval:(req.timeoutMs > 0 ? (NSTimeInterval)req.timeoutMs / 1000.0 : 30.0)];
          for (const auto& header : req.headers) {
            NSString *k = [NSString stringWithUTF8String:header.first.c_str()];
            NSString *v = [NSString stringWithUTF8String:header.second.c_str()];
            if (k && v) {
              [urlRequest setValue:v forHTTPHeaderField:k];
            }
          }

          RnxStreamingDownloadDelegate *delegate =
              [[RnxStreamingDownloadDelegate alloc] initWithDestPath:rawPath
                                                            maxBytes:req.maxBytes
                                                    progressCallback:&onProgress];
          NSURLSessionConfiguration *config = [NSURLSessionConfiguration ephemeralSessionConfiguration];
          config.timeoutIntervalForRequest =
              req.timeoutMs > 0 ? (NSTimeInterval)req.timeoutMs / 1000.0 : 30.0;
          NSURLSession *session = [NSURLSession sessionWithConfiguration:config
                                                                delegate:delegate
                                                           delegateQueue:nil];
          NSURLSessionDataTask *task = [session dataTaskWithRequest:urlRequest];
          [task resume];
          dispatch_semaphore_wait(delegate.semaphore, DISPATCH_TIME_FOREVER);
          [session finishTasksAndInvalidate];

          result.statusCode = (int)delegate.statusCode;
          result.bytesWritten = delegate.bytesWritten;
          result.totalBytes = delegate.totalBytes;

          if (delegate.failed) {
            removeTempFileAtPath(req.destPath);
            result.ok = false;
            const char *code = delegate.errorCode ? delegate.errorCode.UTF8String : "RNX_E_NETWORK";
            const char *msg = delegate.errorMessage ? delegate.errorMessage.UTF8String : "Download failed";
            result.errorJson = formatDownloadErrorJson(code, msg, delegate.retryable);
          } else {
            result.ok = true;
          }
          return result;
        }
      });
}

} // namespace rnx
