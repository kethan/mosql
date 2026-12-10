// Filesystem / process helpers — the sys.rs subset the CLI needs.

import * as fs from "node:fs";
import * as path from "node:path";
import { raise } from "./json.ts";

export function isFile(p: string): boolean {
  try {
    return fs.statSync(p).isFile();
  } catch {
    return false;
  }
}

export function isDir(p: string): boolean {
  try {
    return fs.statSync(p).isDirectory();
  } catch {
    return false;
  }
}

export function listDir(dir: string): string[] {
  try {
    return fs.readdirSync(dir);
  } catch {
    raise(`cannot list ${dir}`);
  }
}

export function join(dir: string, name: string): string {
  return path.join(dir, name);
}

export function fileSize(p: string): number {
  try {
    return fs.statSync(p).size;
  } catch {
    return 0;
  }
}

/// Last byte of the file, if any.
export function tailByte(p: string): number | null {
  try {
    const fd = fs.openSync(p, "r");
    try {
      const size = fs.fstatSync(fd).size;
      if (size === 0) return null;
      const buf = Buffer.alloc(1);
      fs.readSync(fd, buf, 0, 1, size - 1);
      return buf[0];
    } finally {
      fs.closeSync(fd);
    }
  } catch {
    return null;
  }
}

export function appendFileSync(p: string, data: Buffer | string): void {
  try {
    fs.appendFileSync(p, data);
  } catch {
    raise(`cannot append ${p}`);
  }
}

export function readStdin(): string {
  try {
    return fs.readFileSync(0, "utf8");
  } catch {
    return "";
  }
}

export function nowMillis(): number {
  return Date.now();
}

export function pid(): number {
  return process.pid;
}

export function pushU64(out: string, value: number): string {
  return out + String(value >>> 0) + String(Math.floor(value / 0x100000000));
}

export function enableUtf8Console(): void {
  // POSIX terminals are UTF-8 already; nothing to do.
}

export function restoreUtf8Console(): void {
  // Nothing to do.
}

export function exit(code: number): never {
  process.exit(code);
}

export function createDirAll(p: string): void {
  try {
    fs.mkdirSync(p, { recursive: true });
  } catch {
    raise(`cannot create directory ${p}`);
  }
}

export function stdoutWrite(text: string): void {
  fs.writeSync(1, text);
}

export function stderrWrite(text: string): void {
  fs.writeSync(2, text);
}
