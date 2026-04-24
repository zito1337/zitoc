# Zito

Zito is an open-sourced, small C-shaped programming language with a VM runtime, FFI, typed collections, structs, enums, and a narrow JIT for hot counted loops. `zitoc` is the compiler and project tool written fully in rust.

Building from source:

```powershell
cargo build
target\debug\zitoc.exe init demo
target\debug\zitoc.exe run demo
```

Then use a minimal scaffold when you do not want the showcase:

```powershell
target\debug\zitoc.exe init demo --clean
```

If you don't want to build the language from source, then just simply download and launch zitoc executable and open it.

Please read [docs.md](docs.md) for the language, compiler layout, manifest, std library, FFI, and JIT notes.
