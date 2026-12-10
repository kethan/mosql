// Entry point — mosql-file/src/main.rs equivalent.
//
// scriptc's `process.argv` is ["scriptc", "<binary>", ...userArgs], so the
// conventional argv[0] must be restored before handing off to the CLI.

import { runAndExit } from "./cli.ts";

runAndExit(["mosql-file", ...process.argv.slice(2)]);
