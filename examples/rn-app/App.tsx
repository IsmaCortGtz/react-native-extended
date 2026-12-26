import { useMemo, useState } from "react";
import { Button, Image, SafeAreaView, ScrollView, StyleSheet, Text, View } from "react-native";

import { native } from "react-native-extended";

const EXTENSION_ID = "com.example.demo";

export default function App() {
  const runtime = useMemo(() => {
    const instance = new native.NativeExtensionRuntime({
      appVersion: "1.0.0",
    });
    instance.registerHostFunction("kv.get", {
      permission: "kv.read",
      codec: "raw",
      handler: async (payload: unknown) => {
        const bytes = payload instanceof Uint8Array ? payload : new Uint8Array();
        return new TextEncoder().encode(`read:${new TextDecoder().decode(bytes)}`);
      },
    });
    return instance;
  }, []);

  const [status, setStatus] = useState("Ready");
  const [assetUri, setAssetUri] = useState<string | null>(null);
  const [installedIds, setInstalledIds] = useState<string[]>([]);

  const handleInstall = async () => {
    try {
      setStatus("Installing from file://...");
      const rec = await runtime.installFromFile("file:///path/to/demo-extension.zip", {
        callbacks: {
          onProgress: (progress) => {
            setStatus(`Progress: ${progress.processedEntries}/${progress.totalEntries}`);
          },
        },
      });
      setStatus(`Installed ${rec.id}@${rec.version}`);
      const uri = await runtime.getAssetUri(rec.id, "assets/icon.png", "all");
      setAssetUri(uri);
      const list = await runtime.storage.list();
      setInstalledIds(list.map((entry) => `${entry.id}@${entry.version}`));
    } catch (err) {
      setStatus(`Install failed: ${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleCall = async () => {
    try {
      const res = await runtime.call(EXTENSION_ID, "echo", { message: "Hello from RN New Arch" });
      setStatus(`WASM result (${res.hostCalls} host calls): ${JSON.stringify(res.data)}`);
    } catch (err) {
      setStatus(`Call failed: ${err instanceof Error ? err.message : String(err)}`);
    }
  };

  const handleUninstall = async () => {
    try {
      await runtime.uninstall(EXTENSION_ID);
      setAssetUri(null);
      setInstalledIds([]);
      setStatus("Uninstalled.");
    } catch (err) {
      setStatus(`Uninstall failed: ${err instanceof Error ? err.message : String(err)}`);
    }
  };

  return (
    <SafeAreaView style={styles.root}>
      <ScrollView contentContainerStyle={styles.body}>
        <Text style={styles.title}>react-native-extended Example</Text>
        <Text style={styles.status}>{status}</Text>
        <View style={styles.actions}>
          <Button title="Install extension (.zip)" onPress={handleInstall} />
          <Button title="Call echo WASM function" onPress={handleCall} />
          <Button title="Uninstall extension" onPress={handleUninstall} />
        </View>
        {assetUri ? <Image source={{ uri: assetUri }} style={styles.preview} /> : null}
        <Text style={styles.meta}>
          Installed: {installedIds.length > 0 ? installedIds.join(", ") : "none"}
        </Text>
      </ScrollView>
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  root: { flex: 1, backgroundColor: "#ffffff" },
  body: { padding: 24, gap: 16 },
  title: { fontSize: 20, fontWeight: "700" },
  status: { fontSize: 14, color: "#334155" },
  actions: { gap: 10 },
  preview: { width: 96, height: 96, borderRadius: 12 },
  meta: { fontSize: 12, color: "#64748b" },
});
