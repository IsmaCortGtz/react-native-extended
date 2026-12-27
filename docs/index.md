---
layout: home

hero:
  name: react-native-extended
  text: Sandboxed extensions for React Native
  tagline: Install, verify, and run .zip extension packages with SHA-256 verified assets and 100% isolated WebAssembly functions across iOS, Android, and Web.
  image:
    src: /icon.svg
    alt: react-native-extended logo
  actions:
    - theme: brand
      text: Get Started
      link: /guide/getting-started
    - theme: alt
      text: iOS & Android Setup
      link: /guide/setup-ios-android
    - theme: alt
      text: View on GitHub
      link: https://github.com/IsmaCortGtz/react-native-extended

features:
  - icon: "🛡️"
    title: Streaming Security Parity
    details: The same Rust validator runs natively on mobile and via WebAssembly on Web—enforcing anti-zip-bomb limits, anti-Zip-Slip checks, SHA-256 hashes, and optional Ed25519 signing.
  - icon: "🧩"
    title: 100% Isolated WASM Functions
    details: Every function lives in its own .wasm module. Compiled modules are cached while each invocation gets a fresh Store and Instance with memory, fuel, and timeout limits.
  - icon: "⚡"
    title: No SharedArrayBuffer on Web
    details: Async host calls run inside a Web Worker over postMessage RPC using JSPI with automatic fallback to resumable wasmi—no COOP or COEP headers needed.
  - icon: "📦"
    title: High-Throughput Binary ABI
    details: Linear-memory ABI v1 supports raw binary buffers (zero JSON or base64 overhead), msgpack, and json for everything from small configs to heavy media conversion.
  - icon: "🔄"
    title: Complete Lifecycle & Repositories
    details: Track extensions by ID with atomic upgrades, automatic rollback, anti-downgrade rules, permission-upgrade prompts, and multi-repository update checks.
  - icon: "🎛️"
    title: Presets & Fine-Grained Overrides
    details: Choose balanced, assetHeavy, dataIntensive, computeHeavy, or strict—then override any limit globally, per extension, or per call.
---
