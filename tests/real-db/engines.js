// Real-database engines for the conformance suite.
//
// Each adapter exposes the same tiny surface so one test matrix can be run
// against every engine:
//
//   { label, exec(sql, params?) -> rows[], close() }
//
// Engines are in-process and Docker-free:
//   sqlite    node:sqlite            real SQLite (JSON1 built in)
//   pg        @electric-sql/pglite   real PostgreSQL compiled to Wasm
//   duckdb    @duckdb/node-api       real DuckDB
//
// Engines that cannot start in the current environment return null and the
// caller skips that column of the matrix, so the suite degrades instead of
// failing on a machine that happens to lack a binary.

const missing = (name, why) => {
  console.log(`  [skip] ${name}: ${why}`);
  return null;
};

// ---------------------------------------------------------------- sqlite

export async function sqliteEngine() {
  try {
    const { DatabaseSync } = await import('node:sqlite');
    const db = new DatabaseSync(':memory:');
    return {
      label: 'sqlite',
      exec(sql) {
        // node:sqlite has no way to ask a prepared statement whether it yields
        // rows, and .all() throws on DDL. SELECT and anything with RETURNING
        // produce rows; everything else is executed with .run(). Deciding on
        // /^select/ alone silently discarded DELETE/UPDATE results.
        const stmt = db.prepare(sql);
        if (/^\s*(select|with)\b/i.test(sql) || /\breturning\b/i.test(sql)) {
          return stmt.all();
        }
        const r = stmt.run();
        return [{ changes: Number(r.changes), lastInsertRowid: Number(r.lastInsertRowid) === 0 ? 0 : Number(r.lastInsertRowid) }];
      },
      close() { db.close(); },
    };
  } catch (e) {
    return missing('sqlite', e.message);
  }
}

// -------------------------------------------------------------- postgres

export async function pgEngine() {
  try {
    const { PGlite } = await import('@electric-sql/pglite');
    const db = await PGlite.create();
    return {
      label: 'pg',
      exec(sql) { return db.query(sql).then((r) => r.rows); },
      close() { return db.close(); },
    };
  } catch (e) {
    return missing('pg', e.message);
  }
}

// ---------------------------------------------------------------- duckdb

export async function duckdbEngine() {
  try {
    const { DuckDBInstance } = await import('@duckdb/node-api');
    const inst = await DuckDBInstance.create(':memory:');
    const conn = await inst.connect();
    return {
      label: 'duckdb',
      async exec(sql) {
        const reader = await conn.runAndReadAll(sql);
        return reader.getRowObjects();
      },
      close() { conn.closeSync(); },
    };
  } catch (e) {
    return missing('duckdb', e.message);
  }
}

// ---------------------------------------------------------------- mysql
//
// mysql-memory-server downloads a portable mysqld, so it needs outbound access
// to cdn.mysql.com. When that is unavailable (CI sandboxes, offline machines)
// this returns null and the mysql column is skipped; set MYSQL_HOST to point
// at a real server instead.

export async function mysqlEngine() {
  const host = process.env.MYSQL_HOST;
  try {
    const mysql = await import('mysql2/promise');
    if (host) {
      const conn = await mysql.createConnection({
        host,
        port: Number(process.env.MYSQL_PORT || 3306),
        user: process.env.MYSQL_USER,
        // MYSQL_PASS is the repo-wide convention (tests/db-helpers.js and
        // .github/workflows set it); MYSQL_PASSWORD is accepted as an alias.
        password: process.env.MYSQL_PASS ?? process.env.MYSQL_PASSWORD,
        database: process.env.MYSQL_DB,
      });
      return {
        label: 'mysql',
        async exec(sql) { const [rows] = await conn.query(sql); return rows; },
        close() { return conn.end(); },
      };
    }
    // mysql-memory-server retries a cdn.mysql.com download and prints a stack
    // trace per attempt; silence it so an offline run is one clean skip.
    if (process.env.MYSQL_EMBED === '0') return missing('mysql', 'MYSQL_EMBED=0');
    const { createDB } = await import('mysql-memory-server');
    process.env.MYSQL_MEMORY_SERVER_SILENT = '1';
    let db;
    try {
      db = await createDB();
    } catch {
      return missing('mysql', 'embedded mysqld unavailable (needs cdn.mysql.com; set MYSQL_HOST to use a server)');
    }
    return {
      label: 'mysql',
      async exec(sql) { const [rows] = await db.query(sql); return rows; },
      close() { return db.stop(); },
    };
  } catch (e) {
    return missing('mysql', String(e?.message || e).split('\n')[0].slice(0, 120));
  }
}

export const ALL_ENGINES = [sqliteEngine, pgEngine, duckdbEngine, mysqlEngine];
