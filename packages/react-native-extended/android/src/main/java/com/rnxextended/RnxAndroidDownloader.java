package com.rnxextended;

import java.io.BufferedInputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Lightweight streaming HTTP/HTTPS downloader backed by Android's standard
 * {@link HttpURLConnection}. Writes chunks directly to disk with a fixed 64 KB buffer
 * so Rust (`rnx-core` / `rnx-ffi`) requires zero HTTP/TLS dependencies.
 */
public final class RnxAndroidDownloader {
  private static final int BUFFER_SIZE = 64 * 1024;

  private RnxAndroidDownloader() {}

  /**
   * Called from native C++ via JNI. Invokes {@link #nativeOnProgress(long, long, long)} after
   * each chunk is written; returning {@code false} aborts the transfer and deletes the partial file.
   *
   * @return JSON outcome string: {@code {"ok":true,"statusCode":...,"bytesWritten":...,"totalBytes":...}}
   *     or {@code {"ok":false,"code":"...","message":"...","retryable":...}}.
   */
  public static String download(
      String urlStr,
      String destPath,
      long maxBytes,
      int timeoutMs,
      String[] headerNames,
      String[] headerValues,
      long callbackHandle) {
    String normalizedPath = destPath.startsWith("file://") ? destPath.substring(7) : destPath;
    File destFile = new File(normalizedPath);
    File parent = destFile.getParentFile();
    if (parent != null && !parent.exists() && !parent.mkdirs()) {
      return errorJson("RNX_E_IO", "Failed to create download directory", false);
    }

    HttpURLConnection conn = null;
    InputStream in = null;
    FileOutputStream out = null;

    try {
      URL url = new URL(urlStr);
      conn = (HttpURLConnection) url.openConnection();
      conn.setInstanceFollowRedirects(true);
      conn.setUseCaches(false);
      conn.setRequestMethod("GET");
      int effectiveTimeout = timeoutMs > 0 ? timeoutMs : 30000;
      conn.setConnectTimeout(effectiveTimeout);
      conn.setReadTimeout(effectiveTimeout);

      if (headerNames != null && headerValues != null) {
        int count = Math.min(headerNames.length, headerValues.length);
        for (int i = 0; i < count; i++) {
          if (headerNames[i] != null && headerValues[i] != null) {
            conn.setRequestProperty(headerNames[i], headerValues[i]);
          }
        }
      }

      int statusCode = conn.getResponseCode();
      if (statusCode < 200 || statusCode >= 300) {
        boolean retryable = statusCode >= 500 || statusCode == 429;
        return errorJson("RNX_E_NETWORK", "HTTP " + statusCode + " fetching archive", retryable);
      }

      long totalBytes = conn.getContentLengthLong();
      if (maxBytes > 0 && totalBytes > 0 && totalBytes > maxBytes) {
        return errorJson(
            "RNX_E_LIMIT_EXCEEDED",
            "Declared Content-Length (" + totalBytes + ") exceeds maxBytes (" + maxBytes + ")",
            false);
      }

      in = new BufferedInputStream(conn.getInputStream(), BUFFER_SIZE);
      out = new FileOutputStream(destFile, false);
      byte[] buffer = new byte[BUFFER_SIZE];
      long received = 0;
      int read;

      while ((read = in.read(buffer)) != -1) {
        if (maxBytes > 0 && received + read > maxBytes) {
          closeQuietly(out);
          out = null;
          deleteQuietly(destFile);
          return errorJson(
              "RNX_E_LIMIT_EXCEEDED",
              "Streamed download exceeded limit (" + maxBytes + " bytes)",
              false);
        }
        out.write(buffer, 0, read);
        received += read;
        if (!nativeOnProgress(callbackHandle, received, totalBytes)) {
          closeQuietly(out);
          out = null;
          deleteQuietly(destFile);
          return errorJson("RNX_E_ABORTED", "Download aborted by caller", false);
        }
      }

      out.flush();
      return "{\"ok\":true,\"statusCode\":"
          + statusCode
          + ",\"bytesWritten\":"
          + received
          + ",\"totalBytes\":"
          + totalBytes
          + "}";
    } catch (IOException ex) {
      closeQuietly(out);
      out = null;
      deleteQuietly(destFile);
      String msg = ex.getMessage() != null ? ex.getMessage() : "HttpURLConnection download failed";
      return errorJson("RNX_E_NETWORK", msg, true);
    } finally {
      closeQuietly(out);
      closeQuietly(in);
      if (conn != null) {
        conn.disconnect();
      }
    }
  }

  private static native boolean nativeOnProgress(
      long callbackHandle, long receivedBytes, long totalBytes);

  private static void closeQuietly(java.io.Closeable closeable) {
    if (closeable != null) {
      try {
        closeable.close();
      } catch (IOException ignored) {
      }
    }
  }

  private static void deleteQuietly(File file) {
    if (file != null && file.exists()) {
      //noinspection ResultOfMethodCallIgnored
      file.delete();
    }
  }

  private static String errorJson(String code, String message, boolean retryable) {
    return "{\"ok\":false,\"code\":\""
        + escapeJson(code)
        + "\",\"message\":\""
        + escapeJson(message)
        + "\",\"retryable\":"
        + (retryable ? "true" : "false")
        + "}";
  }

  private static String escapeJson(String input) {
    if (input == null) {
      return "";
    }
    StringBuilder sb = new StringBuilder(input.length() + 8);
    for (int i = 0; i < input.length(); i++) {
      char c = input.charAt(i);
      switch (c) {
        case '"':
          sb.append("\\\"");
          break;
        case '\\':
          sb.append("\\\\");
          break;
        case '\b':
          sb.append("\\b");
          break;
        case '\f':
          sb.append("\\f");
          break;
        case '\n':
          sb.append("\\n");
          break;
        case '\r':
          sb.append("\\r");
          break;
        case '\t':
          sb.append("\\t");
          break;
        default:
          sb.append(c);
          break;
      }
    }
    return sb.toString();
  }
}
