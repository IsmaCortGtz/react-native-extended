#if defined(__ANDROID__)

#include "RnxNativeDownloader.h"

#include <jni.h>
#include <string>

namespace {

JavaVM* gJavaVm = nullptr;
jclass gDownloaderClass = nullptr;
jmethodID gDownloadMethod = nullptr;

class ScopedJniEnv {
 public:
  ScopedJniEnv() {
    if (gJavaVm == nullptr) {
      return;
    }
    const jint res = gJavaVm->GetEnv(reinterpret_cast<void**>(&env_), JNI_VERSION_1_6);
    if (res == JNI_EDETACHED) {
      if (gJavaVm->AttachCurrentThread(&env_, nullptr) == JNI_OK) {
        attached_ = true;
      } else {
        env_ = nullptr;
      }
    }
  }

  ~ScopedJniEnv() {
    if (attached_ && gJavaVm != nullptr) {
      gJavaVm->DetachCurrentThread();
    }
  }

  JNIEnv* get() const { return env_; }

 private:
  JNIEnv* env_ = nullptr;
  bool attached_ = false;
};

int64_t parseJsonLong(const std::string& json, const std::string& key, int64_t fallback) {
  const std::string token = "\"" + key + "\":";
  const auto pos = json.find(token);
  if (pos == std::string::npos) {
    return fallback;
  }
  size_t i = pos + token.size();
  bool neg = false;
  if (i < json.size() && json[i] == '-') {
    neg = true;
    ++i;
  }
  if (i >= json.size() || json[i] < '0' || json[i] > '9') {
    return fallback;
  }
  int64_t val = 0;
  while (i < json.size() && json[i] >= '0' && json[i] <= '9') {
    val = val * 10 + (json[i] - '0');
    ++i;
  }
  return neg ? -val : val;
}

std::string parseJsonString(const std::string& json, const std::string& key) {
  const std::string token = "\"" + key + "\":\"";
  const auto pos = json.find(token);
  if (pos == std::string::npos) {
    return {};
  }
  std::string out;
  size_t i = pos + token.size();
  while (i < json.size() && json[i] != '"') {
    if (json[i] == '\\' && i + 1 < json.size()) {
      ++i;
      out += json[i];
    } else {
      out += json[i];
    }
    ++i;
  }
  return out;
}

void registerAndroidPlatformDownloader() {
  rnx::setPlatformDownloader(
      [](const rnx::DownloadRequest& req,
         const rnx::DownloadProgressCallback& onProgress) -> rnx::DownloadResult {
        rnx::DownloadResult result;
        ScopedJniEnv scoped;
        JNIEnv* env = scoped.get();
        if (env == nullptr || gDownloaderClass == nullptr || gDownloadMethod == nullptr) {
          result.ok = false;
          result.errorJson = rnx::formatDownloadErrorJson(
              "RNX_E_UNAVAILABLE", "Android JNI downloader is not initialized");
          return result;
        }

        jstring jUrl = env->NewStringUTF(req.url.c_str());
        jstring jDest = env->NewStringUTF(req.destPath.c_str());
        jclass stringClass = env->FindClass("java/lang/String");
        const jsize headerCount = static_cast<jsize>(req.headers.size());
        jobjectArray jNames = env->NewObjectArray(headerCount, stringClass, nullptr);
        jobjectArray jValues = env->NewObjectArray(headerCount, stringClass, nullptr);
        for (jsize i = 0; i < headerCount; ++i) {
          jstring k = env->NewStringUTF(req.headers[static_cast<size_t>(i)].first.c_str());
          jstring v = env->NewStringUTF(req.headers[static_cast<size_t>(i)].second.c_str());
          env->SetObjectArrayElement(jNames, i, k);
          env->SetObjectArrayElement(jValues, i, v);
          env->DeleteLocalRef(k);
          env->DeleteLocalRef(v);
        }

        const auto handle = reinterpret_cast<jlong>(&onProgress);
        auto jOutcome = static_cast<jstring>(env->CallStaticObjectMethod(
            gDownloaderClass,
            gDownloadMethod,
            jUrl,
            jDest,
            static_cast<jlong>(req.maxBytes),
            static_cast<jint>(req.timeoutMs > 0 ? req.timeoutMs : 30000),
            jNames,
            jValues,
            handle));

        env->DeleteLocalRef(jUrl);
        env->DeleteLocalRef(jDest);
        env->DeleteLocalRef(jNames);
        env->DeleteLocalRef(jValues);
        env->DeleteLocalRef(stringClass);

        if (env->ExceptionCheck()) {
          env->ExceptionClear();
          rnx::removeTempFileAtPath(req.destPath);
          result.ok = false;
          result.errorJson = rnx::formatDownloadErrorJson(
              "RNX_E_NETWORK", "Android HttpURLConnection threw an exception", true);
          return result;
        }

        if (jOutcome == nullptr) {
          rnx::removeTempFileAtPath(req.destPath);
          result.ok = false;
          result.errorJson = rnx::formatDownloadErrorJson(
              "RNX_E_NETWORK", "Android downloader returned null", true);
          return result;
        }

        const char* utf = env->GetStringUTFChars(jOutcome, nullptr);
        const std::string json = utf != nullptr ? std::string(utf) : "";
        if (utf != nullptr) {
          env->ReleaseStringUTFChars(jOutcome, utf);
        }
        env->DeleteLocalRef(jOutcome);

        if (json.find("\"ok\":true") != std::string::npos) {
          result.ok = true;
          result.statusCode = static_cast<int>(parseJsonLong(json, "statusCode", 200));
          result.bytesWritten = static_cast<uint64_t>(parseJsonLong(json, "bytesWritten", 0));
          result.totalBytes = parseJsonLong(json, "totalBytes", -1);
        } else {
          rnx::removeTempFileAtPath(req.destPath);
          result.ok = false;
          const std::string code = parseJsonString(json, "code");
          const std::string message = parseJsonString(json, "message");
          const bool retryable = json.find("\"retryable\":true") != std::string::npos;
          result.errorJson = rnx::formatDownloadErrorJson(
              code.empty() ? "RNX_E_NETWORK" : code,
              message.empty() ? "Android download failed" : message,
              retryable);
        }
        return result;
      });
}

} // namespace

extern "C" JNIEXPORT jboolean JNICALL
Java_com_rnxextended_RnxAndroidDownloader_nativeOnProgress(
    JNIEnv*,
    jclass,
    jlong callbackHandle,
    jlong receivedBytes,
    jlong totalBytes) {
  auto* cb = reinterpret_cast<const rnx::DownloadProgressCallback*>(callbackHandle);
  if (cb == nullptr || !(*cb)) {
    return JNI_TRUE;
  }
  const bool shouldContinue = (*cb)(
      static_cast<uint64_t>(receivedBytes),
      static_cast<int64_t>(totalBytes));
  return shouldContinue ? JNI_TRUE : JNI_FALSE;
}

extern "C" JNIEXPORT jint JNICALL JNI_OnLoad(JavaVM* vm, void*) {
  gJavaVm = vm;
  JNIEnv* env = nullptr;
  if (vm->GetEnv(reinterpret_cast<void**>(&env), JNI_VERSION_1_6) != JNI_OK) {
    return JNI_ERR;
  }
  jclass localCls = env->FindClass("com/rnxextended/RnxAndroidDownloader");
  if (localCls != nullptr) {
    gDownloaderClass = static_cast<jclass>(env->NewGlobalRef(localCls));
    env->DeleteLocalRef(localCls);
    gDownloadMethod = env->GetStaticMethodID(
        gDownloaderClass,
        "download",
        "(Ljava/lang/String;Ljava/lang/String;JI[Ljava/lang/String;[Ljava/lang/String;J)Ljava/lang/String;");
    if (gDownloadMethod != nullptr) {
      registerAndroidPlatformDownloader();
    }
  } else {
    env->ExceptionClear();
  }
  return JNI_VERSION_1_6;
}

#endif // defined(__ANDROID__)
