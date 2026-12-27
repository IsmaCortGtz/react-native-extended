package com.rnxextended;

import android.content.Context;
import androidx.annotation.NonNull;
import androidx.annotation.Nullable;
import com.facebook.react.BaseReactPackage;
import com.facebook.react.bridge.NativeModule;
import com.facebook.react.bridge.ReactApplicationContext;
import com.facebook.react.module.model.ReactModuleInfoProvider;
import java.io.File;
import java.util.Collections;

/**
 * Registers the C++ TurboModule sandbox path on Android New Architecture (>= 0.76).
 * Actual JSI method binding is performed by the CxxTurboModule registered via autolinking.
 */
public class RnxExtendedPackage extends BaseReactPackage {
  static {
    System.loadLibrary("rnx_extended_cxxmodule");
  }

  private static native void nativeSetDefaultSandboxRoot(@NonNull String path);

  public static synchronized void initializeSandbox(@Nullable Context context) {
    if (context == null) {
      return;
    }
    File sandbox = new File(context.getFilesDir(), "react-native-extended");
    if (!sandbox.exists()) {
      //noinspection ResultOfMethodCallIgnored
      sandbox.mkdirs();
    }
    nativeSetDefaultSandboxRoot(sandbox.getAbsolutePath());
  }

  @Nullable
  @Override
  public NativeModule getModule(@NonNull String name, @NonNull ReactApplicationContext context) {
    initializeSandbox(context);
    return null;
  }

  @NonNull
  @Override
  public ReactModuleInfoProvider getReactModuleInfoProvider() {
    return Collections::emptyMap;
  }
}
