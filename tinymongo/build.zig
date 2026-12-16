const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{});

    // Core module (nostd) — shared by lib, tests, and the CLI.
    // Release builds drop unwind tables: ~4 KB of .eh_frame that the
    // ABI surface and CLI never use (debug keeps them for stack traces).
    const ut: ?std.builtin.UnwindTables = if (optimize == .debug) null else .none;
    // wasm consumers load the lib from JS. No CLI on wasm, and NO
    // wasi-libc: it isn't PIC, so the -dynamic link the exports need
    // would fail — file I/O uses raw WASI syscalls (vfs_wasi.zig).
    const is_wasm = target.result.cpu.arch.isWasm();
    const tm_mod = b.createModule(.{
        .root_source_file = b.path("src/root.zig"),
        .target = target,
        .optimize = optimize,
        .unwind_tables = ut,
        // wasm ships as -dynamic (that's what wires the exports), and
        // wasm-ld -shared rejects non-PIC objects. null = zig's default
        // (auto-PIC for native dylibs), so linux stays byte-identical.
        .pic = if (is_wasm) true else null,
    });

    {
        // Shared library: the C ABI surface (libtinymongo.so/.dylib/.dll,
        // and the .wasm module on wasm — -dynamic is what wires the
        // tm_* exports into the wasm export section).
        const lib = b.addLibrary(.{
            .name = "tinymongo",
            .root_module = tm_mod,
            .linkage = .dynamic,
        });
        b.installArtifact(lib);
    }

    if (!is_wasm) {
        // Standalone CLI. single_threaded keeps std.start from pulling in
        // the signal-stack/TLS machinery (and a page of segment padding) —
        // part of holding the binary in the 15–35 KB band. linux/x86_64
        // (the gated build) boots through the raw-stack entry; every other
        // target uses std's start -> main(Minimal) in cli.zig.
        const exe_root: []const u8 = if (target.result.os.tag == .linux and target.result.cpu.arch == .x86_64)
            "src/cli_linux.zig"
        else
            "src/cli.zig";
        const exe_mod = b.createModule(.{
            .root_source_file = b.path(exe_root),
            .target = target,
            .optimize = optimize,
            .single_threaded = true,
            .unwind_tables = ut,
            .imports = &.{.{ .name = "tinymongo", .module = tm_mod }},
        });
        const exe = b.addExecutable(.{
            .name = "tinymongo",
            .root_module = exe_mod,
        });
        // LTO is a size lever for the linux gate; macos ld64 and the
        // windows linker reject -flto=full, and nothing gates their size.
        if (optimize != .debug and target.result.os.tag == .linux and target.result.cpu.arch == .x86_64)
            exe.lto = .full;
        b.installArtifact(exe);
    }

    // Conformance tests: committed vectors from ../conformance.
    const test_mod = b.createModule(.{
        .root_source_file = b.path("tests/conformance.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{.{ .name = "tinymongo", .module = tm_mod }},
    });
    const tests = b.addTest(.{ .root_module = test_mod });
    const run_tests = b.addRunArtifact(tests);

    // Storage roundtrip + C ABI smoke tests (temp files under .zig-cache).
    const store_test_mod = b.createModule(.{
        .root_source_file = b.path("tests/storage.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{.{ .name = "tinymongo", .module = tm_mod }},
    });
    const store_tests = b.addTest(.{ .root_module = store_test_mod });
    const run_store_tests = b.addRunArtifact(store_tests);

    const test_step = b.step("test", "Run the conformance + storage suites");
    test_step.dependOn(&run_tests.step);
    test_step.dependOn(&run_store_tests.step);
}
