// Entry point - mosql-file/src/main.rs equivalent.
//
// scriptc's `process.argv` is ["scriptc", "<binary>", ...userArgs], so the
// conventional argv[0] must be restored before handing off to the CLI.

import { runAndExit } from "./cli.ts";

const raw: string[] = process.argv;
const args: string[] = ["mosql-file"];
for (let i = 2; i < raw.length; i++) args.push(raw[i]);
runAndExit(args);
