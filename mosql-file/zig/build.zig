// Build for mo — pure no-std executable.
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
        // sys.zig's non-x86_64 paths (and tiny-net) call libc directly;
        // on linux curl already pulled it in, so this changes nothing
        // there — it just makes the dependency explicit for windows/mac.
        .link_libc = true,
    });
    // tiny-net: the HTTPS transport for --target (per-OS TLS — system
    // libcurl on Linux, CFNetwork on macOS, WinHTTP on Windows).
    const tn_mod = b.createModule(.{
        .root_source_file = b.path("../../tiny-net/src/tiny_net.zig"),
        .target = target,
        .optimize = optimize,
        // tiny-net declares libc syscalls (open/read/socket/…) and curl
        // with extern "c" — zig requires the module to opt into libc.
        .link_libc = true,
    });
    const tiny_net = b.addLibrary(.{
        .name = "tiny_net",
        .root_module = tn_mod,
    });

    const exe = b.addExecutable(.{ .name = "mo", .root_module = root_mod });
    exe.root_module.linkLibrary(tiny_net);
    switch (target.result.os.tag) {
        .linux => {
            // .libcurl holds an untracked x86_64 libcurl.so → runtime
            // .so.N symlink for machines without the -dev package; CI has
            // the real one (and other arches must not pick this up).
            if (target.result.cpu.arch == .x86_64)
                exe.root_module.addLibraryPath(b.path(".libcurl"));
            exe.root_module.linkSystemLibrary("curl", .{});
        },
        .macos => {
            exe.root_module.linkSystemLibrary("curl", .{});
            exe.root_module.linkFramework("CFNetwork", .{});
            exe.root_module.linkFramework("CoreFoundation", .{});
        },
        .windows => {
            exe.root_module.linkSystemLibrary("winhttp", .{});
            // serve's sockets: ws2_32 (winsock) alongside WinHTTP.
            exe.root_module.linkSystemLibrary("ws2_32", .{});
        },
        else => {},
    }
    // LTO is a size lever on the linux gate target; ld64/MSVC reject
    // -flto=full (same call mosql-file's build makes).
    if (optimize != .debug and target.result.os.tag == .linux and target.result.cpu.arch == .x86_64)
        exe.lto = .full;
    b.installArtifact(exe);

    const run_cmd = b.addRunArtifact(exe);
    run_cmd.step.dependOn(b.getInstallStep());
    const run_step = b.step("run", "Run mo");
    run_step.dependOn(&run_cmd.step);
}
