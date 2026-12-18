// Build for mosql-zig — pure no-std executable.
// The root (src/main.zig) exports `_start`, so no std entry is linked;
// `std` here is build-time only (the zig compiler's own build API).
const std = @import("std");

pub fn build(b: *std.Build) void {
    const target = b.standardTargetOptions(.{});
    const optimize = b.standardOptimizeOption(.{});

    const root_mod = b.createModule(.{
        .root_source_file = b.path("src/main.zig"),
        .target = target,
        .optimize = optimize,
        .strip = optimize != .debug,
        .single_threaded = true,
        // tinymongo's lesson: .none drops the unwind tables outright on
        // release builds (the Rust .eh_frame fight, solved at the source).
        .unwind_tables = if (optimize == .debug) null else .none,
    });
    const exe = b.addExecutable(.{ .name = "mosql-zig", .root_module = root_mod });
    // LTO is a size lever on the linux gate target; ld64/MSVC reject
    // -flto=full (same call mosql-file's build makes).
    if (optimize != .debug and target.result.os.tag == .linux and target.result.cpu.arch == .x86_64)
        exe.lto = .full;
    b.installArtifact(exe);

    const run_cmd = b.addRunArtifact(exe);
    run_cmd.step.dependOn(b.getInstallStep());
    const run_step = b.step("run", "Run mosql-zig");
    run_step.dependOn(&run_cmd.step);
}
