const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{});

    // Core module (nostd) — shared by lib, tests, and (later) the CLI.
    const tm_mod = b.createModule(.{
        .root_source_file = b.path("src/root.zig"),
        .target = target,
        .optimize = optimize,
    });

    // Shared library: the C ABI surface (libtinymongo.so/.dylib/.dll).
    const lib = b.addLibrary(.{
        .name = "tinymongo",
        .root_module = tm_mod,
        .linkage = .dynamic,
    });
    b.installArtifact(lib);

    // Standalone CLI.
    const exe_mod = b.createModule(.{
        .root_source_file = b.path("src/cli.zig"),
        .target = target,
        .optimize = optimize,
        .imports = &.{.{ .name = "tinymongo", .module = tm_mod }},
    });
    const exe = b.addExecutable(.{
        .name = "tinymongo",
        .root_module = exe_mod,
    });
    b.installArtifact(exe);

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
