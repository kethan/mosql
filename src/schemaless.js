// ============================================
// SCHEMA-LESS SQL ADAPTER
// ============================================

import { createQueryBuilder, filterOps, exprOps, updateOps, stageHandlers, validate as Validate } from './index.js';
import { createMemorySchemaless } from './adapter/memory/adapter.js';

export { createMemorySchemaless };

/* Copied from v2/src/new.js (renamed) */
/* Contents identical to ensure API continuity */

// Quote MySQL identifiers that collide with reserved words (e.g. a column
// named `longText` lexes as LONGTEXT and must be written as `longText`).
// Falls back to the raw name when Validate rejects it, preserving the
// previous behaviour of letting the database report the error.
// The only columns the adapter adds on its own behalf; they are never part of a
// user-visible schema map.
const ORM_COLUMNS = new Set(['created_at', 'updated_at']);

// Resolve `name` against a schema map regardless of case, returning the key the
// server actually reported. Postgres folds an unquoted identifier to lower case,
// so a column created as `tstzrangeCol` is stored (and reported) as
// `tstzrangecol`. The camelCase spelling cannot be recovered from the map --
// folding is lossy -- so every lookup has to compare case-insensitively or it
// sees a column that plainly exists as missing.
const objectHas = (o, k) => Object.prototype.hasOwnProperty.call(o, k);

const schemaKey = (schema, name) => {
    if (!schema || !schema.columns) return undefined;
    if (objectHas(schema.columns, name)) return name;
    const lower = name.toLowerCase();
    if (objectHas(schema.columns, lower)) return lower;
    for (const k of Object.keys(schema.columns)) if (k.toLowerCase() === lower) return k;
    return undefined;
};

// `Validate.col` quotes where the dialect needs it (mysql backticks, duckdb
// double quotes for keywords like `at`/`order`); sqlite and pg pass through.
const qi = (name, database) => {
    if (database !== 'mysql' && database !== 'duckdb') return name;
    try { return Validate.col(name, database); } catch { return name; }
};

// ============================================
// TYPE INFERENCE
// ============================================

const inferSQLType = (value, database) => {
    const types = {
        pg: { string: (v) => v.length > 255 ? 'TEXT' : 'VARCHAR(255)', number: (v) => Number.isInteger(v) ? 'INTEGER' : 'DECIMAL(20,6)', boolean: 'BOOLEAN', date: 'TIMESTAMP', json: 'JSONB' },
        mysql: { string: (v) => (typeof v === 'string' && v.length > 255 ? 'TEXT' : 'VARCHAR(255)'), number: (v) => Number.isInteger(v) ? 'INT' : 'DECIMAL(20,6)', boolean: 'TINYINT(1)', date: 'DATETIME', json: 'JSON' },
        sqlite: { string: 'TEXT', number: (v) => Number.isInteger(v) ? 'INTEGER' : 'REAL', boolean: 'INTEGER', date: 'TEXT', json: 'TEXT' },
        // DuckDB is typed like pg (JSON, BOOLEAN, timestamps), not like sqlite.
        // Array.isArray must become JSON, so json is a real type here.
        duckdb: { string: 'VARCHAR', number: (v) => Number.isInteger(v) ? 'INTEGER' : 'DOUBLE', boolean: 'BOOLEAN', date: 'TIMESTAMP', json: 'JSON' },
    };
    const t = types[database];
    if (!t) throw new Error(`umosql: no type mapping for '${database}'`);
    if (value instanceof Date) return t.date;
    if (Array.isArray(value)) return t.json;
    if (typeof value === 'object' && value !== null) return t.json;
    const type = typeof value;
    if (type === 'string') return typeof t.string === 'function' ? t.string(value) : t.string;
    if (type === 'number') return typeof t.number === 'function' ? t.number(value) : t.number;
    if (type === 'boolean') return t.boolean;
    return typeof t.string === 'function' ? t.string('') : t.string;
};

const widenType = (current, next) => {
    const rank = { INTEGER: 1, INT: 1, TINYINT: 1, BIGINT: 2, DECIMAL: 3, REAL: 3, VARCHAR: 4, TEXT: 5 };
    const c = current.replace(/\(.*\)/, '').toUpperCase();
    const n = next.replace(/\(.*\)/, '').toUpperCase();
    return (rank[c] || 0) > (rank[n] || 0) ? current : next;
};

// Compare types ignoring any (length) suffix: information_schema reports
// MySQL VARCHAR as bare 'varchar' while our inferred types carry a length,
// so 'VARCHAR' and 'VARCHAR(255)' must be treated as the same column type.
const baseType = (type) => String(type || '').replace(/\(.*\)/, '').toUpperCase();

const escapeValue = (value, database) => {
    if (value === null) return 'NULL';
    if (typeof value === 'number') return String(value);
    if (typeof value === 'boolean') return database === 'pg' ? (value ? 'TRUE' : 'FALSE') : (value ? '1' : '0');
    if (value instanceof Date) {
        const pad = (n) => String(n).padStart(2, '0');
        const yyyy = value.getUTCFullYear();
        const mm = pad(value.getUTCMonth() + 1);
        const dd = pad(value.getUTCDate());
        const hh = pad(value.getUTCHours());
        const mi = pad(value.getUTCMinutes());
        const ss = pad(value.getUTCSeconds());
        const ts = `${yyyy}-${mm}-${dd} ${hh}:${mi}:${ss}`;
        return `'${ts}'`;
    }
    if (typeof value === 'object') return `'${JSON.stringify(value).replace(/'/g, "''")}'`;
    return `'${String(value).replace(/'/g, "''")}'`;
};

const normalizeResult = (result, database) => {
    if (database === 'mysql' && Array.isArray(result) && result.length === 2) {
        const payload = result[0];
        if (payload && typeof payload === 'object' && !Array.isArray(payload)) {
            return { rows: Array.isArray(payload) ? payload : [], fields: result[1], affectedRows: payload.affectedRows, insertId: payload.insertId };
        }
        return { rows: payload, fields: result[1] };
    }
    if (result && result.rows) {
        return { rows: result.rows, rowCount: result.rowCount, affectedRows: result.rowCount };
    }
    if (Array.isArray(result)) { return { rows: result }; }
    return result;
};

class SQLCollection {
    constructor(name, adapter, config = {}) {
        this.name = name;
        this.adapter = adapter;
        this.database = adapter.database;
        this.schema = config.schema || {};
        this.tableSchema = null;
        this.isInitialized = false;
        this.options = { migrateOnUpdate: config.migrateOnUpdate !== undefined ? !!config.migrateOnUpdate : true, idStrategy: config.idStrategy || 'auto', idColumn: config.idColumn || '_id', idGenerator: typeof config.idGenerator === 'function' ? config.idGenerator : null };
    }
    async initialize() { if (this.isInitialized) return; const exists = await this.adapter.tableExists(this.name); if (!exists && this.schema && Object.keys(this.schema).length) { await this.createTable({}); } this.tableSchema = await this.adapter.getTableSchema(this.name) || { columns: {} }; this.isInitialized = true; }
    async createTable(document) {
        const columns = []; const keys = Array.from(new Set([ ...Object.keys(this.schema || {}), ...Object.keys(document || {}) ]));
        keys.forEach((key) => { if (key === '_id') return; const schemaDef = this.schema[key]; const value = document[key]; const type = (typeof schemaDef === 'string' ? schemaDef : schemaDef?.type) || inferSQLType(value, this.database); const nullable = schemaDef?.required ? ' NOT NULL' : ''; const unique = schemaDef?.unique ? ' UNIQUE' : ''; const defaultValue = schemaDef?.default !== undefined ? ` DEFAULT ${typeof schemaDef.default === 'function' ? escapeValue(schemaDef.default(), this.database) : escapeValue(schemaDef.default, this.database)}` : ''; columns.push(`${qi(key, this.database)} ${type}${nullable}${unique}${defaultValue}`); });
        const idCol = this.options.idColumn; let idColumn; if (this.options.idStrategy === 'auto') { idColumn = this.database === 'pg' ? `${idCol} SERIAL PRIMARY KEY` : this.database === 'mysql' ? `${qi(idCol, this.database)} INT AUTO_INCREMENT PRIMARY KEY` : this.database === 'duckdb' ? `${idCol} BIGINT DEFAULT (nextval('${this.name}_${idCol}_seq')) PRIMARY KEY` : `${idCol} INTEGER PRIMARY KEY AUTOINCREMENT`; } else { const idType = this.database === 'pg' ? 'TEXT' : this.database === 'mysql' ? 'VARCHAR(24)' : 'TEXT'; idColumn = `${qi(idCol, this.database)} ${idType} PRIMARY KEY`; }
        const timestamps = this.database === 'pg' ? 'created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP, updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP' : this.database === 'mysql' ? 'created_at DATETIME DEFAULT CURRENT_TIMESTAMP, updated_at DATETIME DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP' : this.database === 'duckdb' ? 'created_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP, updated_at TIMESTAMP DEFAULT CURRENT_TIMESTAMP' : "created_at TEXT DEFAULT (datetime('now')), updated_at TEXT DEFAULT (datetime('now'))";
        // DuckDB has no AUTOINCREMENT; its equivalent is an explicit sequence
        // supplying the column default. Created before the table, ignored if
        // it already exists.
        if (this.database === 'duckdb' && this.options.idStrategy === 'auto') {
            try { await this.adapter.execute(`CREATE SEQUENCE IF NOT EXISTS ${this.name}_${idCol}_seq`) } catch (e) { }
        }
        const baseColumns = [idColumn, timestamps].join(', ');
        await this.adapter.execute(`CREATE TABLE IF NOT EXISTS ${qi(this.name, this.database)} (${baseColumns})`);
        for (const col of columns) { const addKw = 'ADD COLUMN'; try { await this.adapter.execute(`ALTER TABLE ${qi(this.name, this.database)} ${addKw} ${col}`); } catch (e) {} }
    }
    async migrate(document) {
        const migrations = []; const currentSchema = await this.adapter.getTableSchema(this.name);
        Object.entries(document).forEach(([key, value]) => { if (key === '_id') return; const schemaDef = this.schema[key]; const existing = schemaKey(currentSchema, key); if (!existing) { const type = (typeof schemaDef === 'string' ? schemaDef : schemaDef?.type) || inferSQLType(value, this.database); const nullable = schemaDef?.required ? ' NOT NULL' : ''; const unique = schemaDef?.unique ? ' UNIQUE' : ''; const defaultValue = schemaDef?.default !== undefined ? ` DEFAULT ${typeof schemaDef.default === 'function' ? escapeValue(schemaDef.default(), this.database) : escapeValue(schemaDef.default, this.database)}` : ''; const addKw = 'ADD COLUMN'; migrations.push(`ALTER TABLE ${qi(this.name, this.database)} ${addKw} ${qi(key, this.database)} ${type}${nullable}${unique}${defaultValue}`); this.tableSchema.columns[key] = type; } else { const currentType = currentSchema.columns[existing]; const newType = (typeof schemaDef === 'string' ? schemaDef : schemaDef?.type) || inferSQLType(value, this.database); const widened = widenType(currentType, newType); if (baseType(widened) !== baseType(currentType) && this.database !== 'sqlite') { const alterSQL = this.database === 'pg' ? `ALTER TABLE ${this.name} ALTER COLUMN ${key} TYPE ${widened}` : `ALTER TABLE ${qi(this.name, this.database)} MODIFY COLUMN ${qi(key, this.database)} ${widened}`; migrations.push(alterSQL); this.tableSchema.columns[key] = widened; } } });
        for (const sql of migrations) { try { await this.adapter.execute(sql); } catch (e) { const msg = String(e?.message || e).toLowerCase(); if (!(msg.includes('already exists') || msg.includes('duplicate') || msg.includes('exists'))) throw e; } } this.tableSchema = currentSchema;
    }
    classifyError(e) {
        const code = e?.code;
        const errno = e?.errno;
        const msg = String(e?.message || '').toLowerCase();
        // Check missing COLUMN first: Postgres reports missing columns as
        // 'column "x" ... does not exist' (code 42703), which would otherwise
        // satisfy the generic missing-TABLE 'does not exist' match below.
        // DuckDB's binder reports a missing column as e.g. `Binder Error:
        // Referenced update column logins not found in table!`, with no SQLSTATE.
        const missingColumn = code === '42703' || errno === 1054 || msg.includes('no such column') || msg.includes('unknown column') || msg.includes('column') && msg.includes('not found in table');
        const missingTable = !missingColumn && (code === '42P01' || errno === 1146 || msg.includes('no such table') || msg.includes('does not exist') || msg.includes('unknown table'));
        return { missingTable, missingColumn };
    }
    async execWithDDLRetry(sql, opts = {}) { try { return await this.adapter.execute(sql); } catch (e) { const { missingTable, missingColumn } = this.classifyError(e); if (missingTable) { await this.createTable(opts.docForCreate || {}); return await this.adapter.execute(sql); } if (missingColumn && opts.allowColumnMigrate) { await this.migrate(opts.docForMigrate || {}); return await this.adapter.execute(sql); } throw e; } }
    async addMissingRenameColumns(update) { const renames = update?.$rename; if (!renames || typeof renames !== 'object' || !this.options.migrateOnUpdate) return; for (const [oldField, newField] of Object.entries(renames)) { if (typeof newField !== 'string' || oldField.includes('.') || newField.includes('.') || newField === oldField) continue; if (this.tableSchema?.columns?.[newField]) continue; const fallback = this.database === 'pg' ? 'TEXT' : this.database === 'mysql' ? 'VARCHAR(255)' : 'TEXT'; let type = this.tableSchema?.columns?.[oldField] || fallback; if (this.database === 'mysql' && /^(varchar|char|character)(\(\s*\d+\s*\))?$/i.test(type) && !/\(\s*\d+\s*\)/.test(type)) type = fallback; const addKw = 'ADD COLUMN'; try { await this.adapter.execute(`ALTER TABLE ${qi(this.name, this.database)} ${addKw} ${qi(newField, this.database)} ${type}`); this.tableSchema.columns[newField] = String(type).toUpperCase(); } catch (e) { console.warn(`[schemaless] could not pre-add rename column ${this.name}.${newField}:`, e?.message || e); } } }
    // Serial/AUTO_INCREMENT columns are NOT NULL; a null value must be dropped so the sequence default applies.
    // information_schema reports SERIAL as 'integer' and MySQL auto-increment as 'int', so the declared schema is the source of truth.
    isAutoIdColumn(column) { const def = this.schema?.[column]; const type = String(typeof def === 'string' ? def : def?.type || '').toUpperCase(); if (this.database === 'pg') return type.includes('SERIAL'); if (this.database === 'mysql') return type.includes('AUTO_INCREMENT'); return false; }
    stripAutoIncrements(doc) { const out = { ...doc }; const idCol = this.options.idColumn; for (const key of Object.keys(out)) { const isAutoId = key === idCol && this.options.idStrategy === 'auto'; if (!isAutoId && !this.isAutoIdColumn(key)) continue; if (out[key] === null || out[key] === undefined) delete out[key]; } return out; }
    applyDefaults(document) { const result = { ...document }; Object.entries(this.schema).forEach(([key, def]) => { if (result[key] === undefined && def.default !== undefined) { result[key] = typeof def.default === 'function' ? def.default() : def.default; } }); return result; }
    filterHidden(document) { if (!document) return document; const result = { ...document }; Object.entries(this.schema).forEach(([key, def]) => { if (def.hidden) delete result[key]; }); return result; }
    generateId() { if (this.options.idGenerator) return this.options.idGenerator(); if (this.options.idStrategy === 'mongo') { const ts = Math.floor(Date.now() / 1000).toString(16).padStart(8, '0'); const rand = Array.from({ length: 16 }, () => Math.floor(Math.random() * 16).toString(16)).join(''); return (ts + rand).slice(0, 24); } return null; }
    async insertOne(document) { await this.initialize(); const doc = this.applyDefaults(document); const idCol = this.options.idColumn; const nonAuto = this.options.idStrategy !== 'auto'; if (nonAuto) { if (!doc[idCol]) doc[idCol] = this.generateId(); }
        if (Object.keys(this.tableSchema.columns).length === 0) { await this.createTable(doc); this.tableSchema = await this.adapter.getTableSchema(this.name); }
        await this.migrate(doc);
        const insert = this.stripAutoIncrements(doc);
        // DuckDB supports RETURNING like pg, and has no insertId/lastInsertRowid.
        const sql = this.adapter.buildInsert(this.name, [insert], this.database === 'pg' || this.database === 'duckdb' ? { returning: [idCol] } : {});
        const result = await this.execWithDDLRetry(sql, { docForCreate: doc, docForMigrate: doc, allowColumnMigrate: true });
        const insertedId = nonAuto ? insert[idCol] : (result.insertId || result.rows?.[0]?.[idCol] || result.lastInsertRowid);
        return { insertedId, acknowledged: true };
    }
    async insertMany(documents) { const ids = []; for (const doc of documents) { const result = await this.insertOne(doc); ids.push(result.insertedId); } return { insertedIds: ids, acknowledged: true }; }
    async find(query = {}, projection = null, options = {}) { const state = { query, projection: projection ?? options?.select ?? null, sort: options?.sort || options?.order, skip: options?.skip ?? options?.offset, limit: options?.limit, distinct: options?.distinct, }; const self = this; const cursor = { sort(obj) { state.sort = obj; return this; }, skip(n) { state.skip = n; return this; }, limit(n) { state.limit = n; return this; }, distinct() { state.distinct = true; return this; }, async toArray() { await self.initialize(); const hasOpts = !!(state.sort || state.distinct || state.limit != null || state.skip != null); const sql = hasOpts ? self.adapter.buildFindWithOptions(self.name, state.query, state.projection, { sort: state.sort, limit: state.limit, skip: state.skip, distinct: state.distinct }) : self.adapter.buildFind(self.name, state.query, state.projection); const result = await self.execWithDDLRetry(sql, { docForCreate: {}, allowColumnMigrate: false }); const rows = (result.rows || result).map(row => self.filterHidden(row)); return rows; }, async count() { const arr = await this.toArray(); return arr.length; } }; return cursor; }
    async findOne(query = {}, projection = null) { await this.initialize(); const sql = this.adapter.buildFind(this.name, query, projection); const result = await this.execWithDDLRetry(sql, { docForCreate: {}, allowColumnMigrate: false }); const rows = result.rows || result; return rows[0] ? this.filterHidden(rows[0]) : null; }
    async updateOne(query, update) { await this.initialize(); await this.addMissingRenameColumns(update); const preCountSQL = this.adapter.buildCount(this.name, query); const preCountRes = await this.execWithDDLRetry(preCountSQL, { docForCreate: {}, allowColumnMigrate: false }); const preRow = preCountRes.rows?.[0] || preCountRes[0]; const matchedCount = Math.min(1, parseInt(preRow?.count || 0)); const sql = this.adapter.buildUpdateOne(this.name, query, update); const updDoc = {}; Object.assign(updDoc, update?.$set || {}); if (update?.$currentDate && typeof update.$currentDate === 'object') { for (const k of Object.keys(update.$currentDate)) { updDoc[k] = new Date(); } } for (const [key, val] of Object.entries(update || {})) { if (key && !key.startsWith('$')) { updDoc[key] = val; } } const result = await this.execWithDDLRetry(sql, { docForCreate: {}, docForMigrate: updDoc, allowColumnMigrate: this.options.migrateOnUpdate }); return { matchedCount, modifiedCount: result.affectedRows || result.rowCount || result.changes || 0, acknowledged: true }; }
    async updateMany(query, update) { await this.initialize(); await this.addMissingRenameColumns(update); const preCountSQL = this.adapter.buildCount(this.name, query); const preCountRes = await this.execWithDDLRetry(preCountSQL, { docForCreate: {}, allowColumnMigrate: false }); const preRow = preCountRes.rows?.[0] || preCountRes[0]; const matchedCount = parseInt(preRow?.count || 0); const sql = this.adapter.buildUpdateMany(this.name, query, update); const updDocMany = {}; Object.assign(updDocMany, update?.$set || {}); if (update?.$currentDate && typeof update.$currentDate === 'object') { for (const k of Object.keys(update.$currentDate)) { updDocMany[k] = new Date(); } } for (const [key, val] of Object.entries(update || {})) { if (key && !key.startsWith('$')) { updDocMany[key] = val; } } const result = await this.execWithDDLRetry(sql, { docForCreate: {}, docForMigrate: updDocMany, allowColumnMigrate: this.options.migrateOnUpdate }); return { matchedCount, modifiedCount: result.affectedRows || result.rowCount || result.changes || 0, acknowledged: true }; }
    async upsertOne(query, update, insertDoc = {}) { await this.initialize(); const res = await this.updateOne(query, update); if ((res.modifiedCount || 0) === 0) { const eqs = {}; for (const [k, v] of Object.entries(query || {})) { if (v && typeof v === 'object' && '$eq' in v) eqs[k] = v.$eq; else if (v === null || typeof v !== 'object') eqs[k] = v; } const base = Object.assign({}, eqs, insertDoc, update?.$set || {}); const r = await this.insertOne(base); return { upserted: true, insertedId: r.insertedId, acknowledged: true }; } return { upserted: false, acknowledged: true }; }
    async deleteOne(query) { await this.initialize(); const sql = this.adapter.buildDeleteOne(this.name, query); const result = await this.execWithDDLRetry(sql, { docForCreate: {}, allowColumnMigrate: false }); return { deletedCount: result.affectedRows || result.rowCount || result.changes || 0, acknowledged: true }; }
    async deleteMany(query = {}) { await this.initialize(); const sql = this.adapter.buildDeleteMany(this.name, query); const result = await this.execWithDDLRetry(sql, { docForCreate: {}, allowColumnMigrate: false }); return { deletedCount: result.affectedRows || result.rowCount || result.changes || 0, acknowledged: true }; }
    async countDocuments(query = {}) { await this.initialize(); const sql = this.adapter.buildCount(this.name, query); const result = await this.execWithDDLRetry(sql, { docForCreate: {}, allowColumnMigrate: false }); const row = result.rows?.[0] || result[0]; return parseInt(row?.count || 0); }
    async estimatedDocumentCount() { return this.countDocuments({}); }
    async distinct(field, query = {}) { await this.initialize(); const sql = this.adapter.buildDistinct(this.name, field, query); const result = await this.execWithDDLRetry(sql, { docForCreate: {}, allowColumnMigrate: false }); const rows = result.rows || result; return rows.map(r => Object.values(r)[0]); }
    async findMany(opts = {}) { await this.initialize(); const { filter = {}, projection = null, includeTotal } = opts; const sort = opts.sort || opts.order; const limit = opts.limit; const offset = opts.offset ?? opts.skip; const page = opts.page ?? opts.pageIndex; const pageSize = opts.pageSize ?? limit; const distinct = opts.distinct; const select = opts.select ?? projection; const finalLimit = pageSize != null ? pageSize : limit; const finalSkip = page != null && pageSize != null ? Math.max(0, (page - 1) * pageSize) : (offset != null ? offset : undefined); const sql = this.adapter.buildFindWithOptions(this.name, filter, select, { sort, limit: finalLimit, skip: finalSkip, distinct }); const result = await this.execWithDDLRetry(sql, { docForCreate: {}, allowColumnMigrate: false }); const items = (result.rows || result).map(row => this.filterHidden(row)); let total = undefined; if (includeTotal) { const csql = this.adapter.buildCount(this.name, filter); const cres = await this.execWithDDLRetry(csql, { docForCreate: {}, allowColumnMigrate: false }); const row = cres.rows?.[0] || cres[0]; total = parseInt(row?.count || 0); } return { items, total, page: page != null ? page : undefined, pageSize: pageSize != null ? pageSize : finalLimit }; }
    async aggregate(pipeline) { await this.initialize(); const sql = this.adapter.buildAggregate(this.name, pipeline); const result = await this.adapter.execute(sql); return (result.rows || result).map(row => this.filterHidden(row)); }
    async createIndex(field, options = {}) { const name = options.name || `idx_${this.name}_${field.replace(/\./g, '_')}`; const unique = options.unique ? 'UNIQUE' : ''; const type = this.database === 'pg' && options.type ? `USING ${options.type.toUpperCase()}` : ''; if (this.database === 'mysql') { const existing = await this.adapter.execute(`SHOW INDEX FROM ${qi(this.name, this.database)} WHERE Key_name = '${name}'`); const rows = existing.rows || existing; if (!rows || rows.length === 0) { await this.adapter.execute(`CREATE ${unique} INDEX ${qi(name, this.database)} ON ${qi(this.name, this.database)} (${qi(field, this.database)})`.trim()); } } else { await this.adapter.execute(`CREATE ${unique} INDEX IF NOT EXISTS ${name} ON ${this.name} ${type} (${field})`.trim()); } return { acknowledged: true }; }
    async dropColumn(column) { if (this.database === 'sqlite') throw new Error('SQLite does not support DROP COLUMN'); await this.adapter.execute(`ALTER TABLE ${qi(this.name, this.database)} DROP COLUMN ${qi(column, this.database)}`); if (this.tableSchema && this.tableSchema.columns) { delete this.tableSchema.columns[column]; } return { acknowledged: true }; }
}

export const createSQLAdapter = (config = {}) => {
    const { database = 'sqlite', execute, queryBuilder } = config;
    if (!execute) throw new Error('execute function is required');
    if (!queryBuilder) throw new Error('queryBuilder is required (pass createQueryBuilder({...}))');
    const adapter = {
        database,
        async execute(sql, params = []) { const result = await execute(sql, params); return normalizeResult(result, database); },
        async tableExists(tableName) { try { const sql = database === 'pg' || database === 'duckdb' ? `SELECT EXISTS (SELECT 1 FROM information_schema.tables WHERE table_schema = '${database === 'duckdb' ? 'main' : 'public'}' AND table_name = '${tableName}')` : database === 'mysql' ? `SELECT COUNT(*) as count FROM information_schema.tables WHERE table_name = '${tableName}' AND table_schema = DATABASE()` : `SELECT name FROM sqlite_master WHERE type='table' AND name='${tableName}'`; const result = await this.execute(sql); const row = result.rows?.[0] || result[0]; return !!(row?.exists || row?.count || row?.name); } catch (e) { return false; } },
        async getTableSchema(tableName) { const sql = database === 'pg' || database === 'duckdb' ? `SELECT column_name, data_type FROM information_schema.columns WHERE table_name = '${tableName}'` : database === 'mysql' ? `SELECT COLUMN_NAME, DATA_TYPE FROM information_schema.columns WHERE TABLE_NAME = '${tableName}' AND TABLE_SCHEMA = DATABASE()` : `PRAGMA table_info(${tableName})`; const result = await this.execute(sql); const rows = result.rows || result; const schema = { columns: {}, originalNames: {} }; rows.forEach(row => { const columnName = row.column_name || row.COLUMN_NAME || row.name; const columnType = row.data_type || row.DATA_TYPE || row.type; // A column exists in the table but was stored folded: Postgres lowercases an
        // unquoted identifier, so `tstzrangeCol` is reported as `tstzrangecol`.
        // MySQL is case-insensitive too, and sqlite preserves case. Key the map
        // by a lowercased name AND keep the original, so a caller writing the
        // camelCase name it created the column with still finds it. Without
        // this, every not-actually-missing column produced a failing ALTER TABLE
        // ("column ... already exists") on each migrate().
        // Only the two timestamp columns the adapter itself creates are dropped
        // by exact name -- prefix matching also hid user columns such as
        // `created_by`, which then never appeared in the schema.
        if (!columnName || columnName === '_id' || ORM_COLUMNS.has(columnName.toLowerCase())) return;
        schema.columns[columnName] = String(columnType || '').toUpperCase();
        const lower = columnName.toLowerCase();
        if (!(lower in schema.columns)) schema.columns[lower] = schema.columns[columnName];
        if (!objectHas(schema.originalNames, lower)) schema.originalNames[lower] = columnName;
    });
    return schema; },
        buildInsert(tableName, documents, options = {}) { return queryBuilder.insertMany(tableName, documents, database, options); },
        buildFind(tableName, query, projection) { return queryBuilder.collection(tableName, database).find(query, projection).toSQL(); },
        buildFindWithOptions(tableName, query, projection, options = {}) { let q = queryBuilder.collection(tableName, database).find(query, projection); if (options.sort) q = q.sort(options.sort); if (options.limit != null) q = q.limit(options.limit); if (options.skip != null) q = q.skip(options.skip); if (options.distinct) q = q.distinct(); return q.toSQL(); },
        buildUpdateOne(tableName, query, update) { return queryBuilder.collection(tableName, database).updateOne(query, update); },
        buildUpdateMany(tableName, query, update) { return queryBuilder.collection(tableName, database).updateMany(query, update); },
        buildDeleteOne(tableName, query) { return queryBuilder.collection(tableName, database).deleteOne(query); },
        buildDeleteMany(tableName, query) { return queryBuilder.collection(tableName, database).deleteMany(query, { allowDeleteAll: true }); },
        buildCount(tableName, query) { return queryBuilder.collection(tableName, database).countDocuments(query); },
        buildAggregate(tableName, pipeline) { return queryBuilder.aggregate(pipeline)(tableName, database); },
        buildDistinct(tableName, field, query) { return queryBuilder.collection(tableName, database).distinct(field, query); },
        collection(name, config) { return new SQLCollection(name, this, config); },
        async dropCollection(name) { const sql = this.database === 'pg' ? `DROP TABLE IF EXISTS ${name} CASCADE` : this.database === 'mysql' ? `DROP TABLE IF EXISTS ${qi(name, this.database)}` : `DROP TABLE IF EXISTS ${name}`; await this.execute(sql); return { acknowledged: true }; },
        async listCollections() { const sql = database === 'pg' || database === 'duckdb' ? `SELECT table_name FROM information_schema.tables WHERE table_schema = '${database === 'duckdb' ? 'main' : 'public'}'` : database === 'mysql' ? `SELECT TABLE_NAME FROM information_schema.tables WHERE TABLE_SCHEMA = DATABASE()` : `SELECT name FROM sqlite_master WHERE type='table'`; const result = await this.execute(sql); const rows = result.rows || result; return rows.map(row => row.table_name || row.TABLE_NAME || row.name); },
        async createTableWithSchema(tableName, schema = {}) { let mapped = schema; if (schema && schema.properties) { const props = schema.properties; const req = Array.isArray(schema.required) ? new Set(schema.required) : new Set(); // DuckDB is typed like pg (real JSON, BOOLEAN, TIMESTAMP, VARCHAR(n)), but has
// no JSONB, so `array`/`object` map to JSON rather than TEXT as they did when
// this fell through to the sqlite branch. `d === 'duckdb'` keeps the pg-shaped
// answers without repeating every ternary.
            const d = database === 'duckdb' ? 'pg' : database;
            const toType = (p) => { if (p.type === 'string') { if (p.format === 'date-time') return d === 'pg' ? 'TIMESTAMP' : d === 'mysql' ? 'DATETIME' : 'TEXT'; if (p.maxLength && d === 'pg') return `VARCHAR(${p.maxLength})`; if (p.maxLength && d === 'mysql') return `VARCHAR(${p.maxLength})`; return d === 'pg' ? 'TEXT' : d === 'mysql' ? 'VARCHAR(255)' : 'TEXT'; } if (p.type === 'integer') return d === 'pg' ? 'INTEGER' : d === 'mysql' ? 'INT' : 'INTEGER'; if (p.type === 'number') return d === 'pg' ? 'DECIMAL(20,6)' : d === 'mysql' ? 'DECIMAL(20,6)' : 'REAL'; if (p.type === 'boolean') return d === 'pg' ? 'BOOLEAN' : d === 'mysql' ? 'TINYINT(1)' : 'INTEGER'; if (p.type === 'array' || p.type === 'object') return d === 'pg' ? (database === 'pg' ? 'JSONB' : 'JSON') : d === 'mysql' ? 'JSON' : 'TEXT'; return d === 'pg' ? 'TEXT' : d === 'mysql' ? 'VARCHAR(255)' : 'TEXT'; }; const m = {}; for (const [k, p] of Object.entries(props)) { m[k] = { type: toType(p), required: req.has(k), default: p.default }; } mapped = m; } const coll = new SQLCollection(tableName, this, { schema: mapped }); await coll.createTable({}); return { acknowledged: true }; },
        async addColumn(tableName, columnName, type, options = {}) { const nullable = options.required ? ' NOT NULL' : ''; const unique = options.unique ? ' UNIQUE' : ''; const def = options.default !== undefined ? ` DEFAULT ${escapeValue(typeof options.default === 'function' ? options.default() : options.default, database)}` : ''; const addKw = 'ADD COLUMN'; const sql = `ALTER TABLE ${qi(tableName, database)} ${addKw} ${qi(columnName, database)} ${type}${nullable}${unique}${def}`; await this.execute(sql); return { acknowledged: true }; },
        async renameColumn(tableName, oldName, newName) { const sql = `ALTER TABLE ${qi(tableName, database)} RENAME COLUMN ${qi(oldName, database)} TO ${qi(newName, database)}`; await this.execute(sql); return { acknowledged: true }; },
        async modifyColumn(tableName, columnName, newType, options = {}) {
            if (database === 'sqlite') throw new Error('SQLite does not support MODIFY COLUMN');
            const nullable = options.required ? ' NOT NULL' : '';
            const unique = options.unique ? ' UNIQUE' : '';
            const def = options.default !== undefined
                ? ` DEFAULT ${escapeValue(typeof options.default === 'function' ? options.default() : options.default, database)}`
                : '';
            const tbl = qi(tableName, database);
            const col = qi(columnName, database);
            // DuckDB has no MODIFY COLUMN; it uses the pg spelling, but unlike MySQL
            // it cannot fold NOT NULL/UNIQUE into the type change, so the extras go
            // out as their own statements. Sending them separately also means a
            // constraint failure cannot leave the new type half-applied.
            if (database === 'duckdb') {
                const stmts = [`ALTER TABLE ${tbl} ALTER COLUMN ${col} TYPE ${newType}`];
                if (options.required) stmts.push(`ALTER TABLE ${tbl} ALTER COLUMN ${col} SET NOT NULL`);
                if (options.unique) stmts.push(`ALTER TABLE ${tbl} ADD CONSTRAINT ${qi(`uq_${tableName}_${columnName}`, database)} UNIQUE (${col})`);
                if (def) stmts.push(`ALTER TABLE ${tbl} ALTER COLUMN ${col} SET ${def.trim()}`);
                await this.execute(stmts.join('; '));
                return { acknowledged: true };
            }
            const sql = database === 'pg'
                ? `ALTER TABLE ${tableName} ALTER COLUMN ${columnName} TYPE ${newType}`
                : `ALTER TABLE ${qi(tableName, database)} MODIFY COLUMN ${qi(columnName, database)} ${newType}${nullable}${unique}${def}`;
            await this.execute(sql);
            return { acknowledged: true };
        },
        async dropIndex(tableName, indexName) { const sql = database === 'pg' ? `DROP INDEX IF EXISTS ${indexName}` : database === 'mysql' ? `DROP INDEX ${qi(indexName, database)} ON ${qi(tableName, database)}` : `DROP INDEX IF EXISTS ${indexName}`; await this.execute(sql); return { acknowledged: true }; },
        async dropColumn(tableName, columnName) { return this.collection(tableName).dropColumn(columnName); },
        async createIndex(tableName, field, options = {}) { return this.collection(tableName).createIndex(field, options); },
    };
    return adapter;
};

export const createSchemalessAdapter = (client, database = 'memory', { debug = false } = {}) => {
    const qb = createQueryBuilder({ filterOps, exprOps, updateOps, stageHandlers, debug });
    let execute;
    if (database === 'memory') {
        return createMemorySchemaless();
    } else if (database === 'sqlite') {
        execute = async (sql, params = []) => {
            const up = sql.trim().toUpperCase();
            if (up.startsWith('SELECT') || up.startsWith('PRAGMA')) return client.prepare(sql).all(...params);
            const info = client.prepare(sql).run(...params);
            return { changes: info.changes, lastInsertRowid: info.lastInsertRowid };
        };
    } else if (database === 'pg') {
        execute = async (sql, params = []) => {
            const res = await client.query(sql, params);
            return { rows: res.rows, rowCount: res.rowCount };
        };
    } else if (database === 'mysql') {
        execute = async (sql, params = []) => {
            return await client.execute(sql, params);
        };
    } else if (database === 'duckdb') {
        const conn = client.conn || client;
        // DuckDB returns BIGINT for COUNT/SUM but a JS number for AVG and for
        // stored columns. Every other backend here yields numbers, so narrow
        // BigInt back to Number at the boundary rather than making callers
        // handle a type that only appears in aggregate output. Values outside
        // the safe range stay BigInt: better a surprise than silent precision
        // loss.
        const MAX = 9007199254740991n;
        const narrow = (v) => {
            // TIMESTAMP/DATE arrive as `{ micros: BigInt, days?: number }`, not
            // a Date, so every backend except this one would return a Date and
            // duckdb would return an object. Convert here.
            if (v && typeof v === 'object' && !(v instanceof Date) && typeof v.micros === 'bigint') {
                return new Date(Number(v.micros / 1000n));
            }
            if (typeof v === 'bigint' && v <= MAX && v >= -MAX) return Number(v);
            return v;
        };
        const narrowRow = (row) => {
            for (const k in row) row[k] = narrow(row[k]);
            return row;
        };
        execute = async (sql, params = []) => {
            const reader = await conn.runAndReadAll(sql, params.length ? params : undefined);
            // rowsChanged is DuckDB's affected-row count; without it every
            // update/delete reports modifiedCount/deletedCount 0.
            return { rows: reader.getRowObjects().map(narrowRow), affectedRows: reader.rowsChanged, rowCount: reader.rowsChanged };
        };
    } else {
        throw new Error('Unsupported database');
    }
    return { adapter: createSQLAdapter({ database, execute, queryBuilder: qb, debug }), client };
};
