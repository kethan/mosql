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
    const test_step = b.step("test", "Run the conformance suite");
    test_step.dependOn(&run_tests.step);
}
