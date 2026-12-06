// ============================================
// MONGODB-TO-SQL QUERY BUILDER
// Optimized single source - ~14 KB minified, ~5-7 KB gzipped
// ============================================

// Minimal utilities (inline to reduce imports)
const isObject = (obj) => typeof obj === 'object' && obj !== null && !Array.isArray(obj);
const is$ = (str) => typeof str === 'string' && str.startsWith('$');
const PATTERN = { W: /[^\w]/g, NUM: /\.(\d+)/g };

// Every JSON path segment ends up inside a SQL *string literal* (`'$.a.b'`,
// `'{a,b}'`, `->>'a'`), so a segment containing a quote or a closing brace can
// end that literal and splice SQL:
//
//   filter({ "profile.x') OR 1=1 --": { $gt: 1 } })
//     -> json_extract(profile, '$.x') OR 1=1 --') > 1
//
// The first segment was already validated as an identifier; the rest were
// interpolated raw. This rejects the characters that can change the structure
// of the surrounding SQL while leaving ordinary keys -- including spaces,
// hyphens and non-ASCII -- legal. Not an allowlist: JSON keys are unconstrained
// and restricting them to [\w-] would break valid documents.
//
// `$` is rejected because SQLite and MySQL parse `'$.a'` as a path, so a `$`
// inside a key is ambiguous with the path syntax rather than a name.
const BAD_SEGMENT = /['"`\\;(){}\[\],\x00-\x1f\x7f]/;
const jsonSeg = (k) => {
    if (typeof k !== 'string' || !k) throw new Error(`Invalid JSON path segment: ${k}`);
    if (k.includes('$') || BAD_SEGMENT.test(k)) throw new Error(`Invalid JSON path segment: ${k}`);
    return k;
};

// ============================================
// VALIDATORS (~400 bytes)
// ============================================

// MySQL 8.0 reserved words (https://dev.mysql.com/doc/refman/8.0/en/keywords.html).
// Used as identifiers (e.g. a column named `longText` == LONGTEXT) they must be
// quoted with backticks, otherwise MySQL throws errno 1064. Quoting only these
// keeps generated SQL for ordinary columns byte-identical.
const MYSQL_RESERVED = new Set(
    ('accessible,add,all,alter,analyze,and,as,asensitive,before,between,bigint,binary,blob,both,by,' +
     'call,cascade,case,change,char,character,check,collate,column,condition,constraint,continue,convert,' +
     'create,cross,cube,cume_dist,current_date,current_time,current_timestamp,current_user,cursor,' +
     'database,databases,day_hour,day_microsecond,day_minute,day_second,dec,decimal,declare,default,' +
     'delayed,delete,dense_rank,desc,describe,deterministic,distinct,distinctrow,div,double,drop,dual,' +
     'each,else,elseif,empty,enclosed,escaped,except,exists,exit,explain,false,fetch,first_value,float,' +
     'float4,float8,for,force,foreign,from,fulltext,function,generated,get,grant,group,grouping,groups,' +
     'having,high_priority,hour_microsecond,hour_minute,hour_second,if,ignore,in,index,infile,inner,inout,' +
     'insensitive,insert,int,int1,int2,int3,int4,int8,integer,intersect,interval,into,io_after_gtids,' +
     'io_before_gtids,is,iterate,join,json_table,key,keys,kill,lag,last_value,lateral,lead,leading,leave,' +
     'left,like,limit,linear,lines,load,localtime,localtimestamp,lock,long,longblob,longtext,loop,' +
     'low_priority,master_bind,master_ssl_verify_server_cert,match,maxvalue,mediumblob,mediumint,' +
     'mediumtext,middleint,minute_microsecond,minute_second,mod,modifies,natural,not,no_write_to_binlog,' +
     'nth_value,ntile,null,numeric,of,on,optimize,optimizer_costs,option,optionally,or,order,out,outer,' +
     'outfile,over,partition,percent_rank,precision,primary,procedure,purge,range,rank,read,reads,' +
     'read_write,real,recursive,references,regexp,release,rename,repeat,replace,require,resignal,restrict,' +
     'return,revoke,right,rlike,row,rows,row_number,schema,schemas,second_microsecond,select,sensitive,' +
     'separator,set,show,signal,smallint,spatial,specific,sql,sqlexception,sqlstate,sqlwarning,' +
     'sql_big_result,sql_calc_found_rows,sql_small_result,ssl,starting,stored,straight_join,system,table,' +
     'terminated,then,tinyblob,tinyint,tinytext,to,trailing,trigger,true,undo,union,unique,unlock,' +
     'unsigned,update,usage,use,using,utc_date,utc_time,utc_timestamp,values,varbinary,varchar,' +
     'varcharacter,varying,virtual,when,where,while,window,with,write,xor,year_month,zerofill,_filename').split(',')
);

// DuckDB speaks the Postgres dialect for JSON, booleans, timestamps and
// RETURNING, so every "is this Postgres?" branch below covers both. Keep the
// check in one place: it is the difference between adding a dialect and
// forking thirty conditionals.
const isPg = (db) => db === 'pg' || db === 'duckdb';
// DuckDB spellings used by the JSON branches: `col->>'a'->>'b'` to read a path
// and json_object() to build the patch that json_merge_patch() will merge in.
const dGet = (c, ks) => `(${c}${ks.map(k => `->>'${jsonSeg(k)}'`).join('')})`;
const dObj = (ks, leaf) => ks.reduceRight((acc, k) => `json_object('${jsonSeg(k)}', ${acc})`, leaf);

// DuckDB reads files and table functions in the FROM clause (`'x.parquet'`,
// `read_parquet('x.parquet')`). Those are not identifiers, so they skip the
// `\w+` rule below — but only these shapes, and never with a quote, semicolon
// or backslash inside, which is what would turn a table name into SQL.
const DUCKDB_FILE = /^(?:'[^'\\;]*\.(?:parquet|csv|tsv|json|ndjson|jsonl)'|read_(?:csv(?:_auto)?|json(?:_auto)?|parquet)\('[^'\\;]*'\))$/;

// DuckDB keywords that cannot be used as a bare identifier. Derived by running
// `ALTER TABLE probe ADD COLUMN <name> TEXT` against DuckDB 2.x and keeping every
// name it rejected -- 68 of ~150 tried, including `at`, `order`, `group`, `end`
// and `type`, which are ordinary field names in real documents. Unquoted they
// raise `Parser Error: syntax error at or near "at"`, so leaving an INSERT on
// that path is a hard failure rather than a wrong answer.
const DUCKDB_RESERVED = new Set(
    ('at,order,group,from,to,table,column,select,where,end,offset,limit,default,' +
     'check,primary,references,constraint,desc,asc,case,when,then,else,and,or,' +
     'not,null,true,false,all,any,some,like,in,is,distinct,union,create,having,' +
     'qualify,pivot,unpivot,window,array,lateral,natural,using,on,join,left,right,' +
     'inner,outer,full,cross,as,by,do,for,describe,show,analyze,only,both,leading,' +
     'trailing,similar,glob').split(',')
);

// Validating an identifier is pure and the same handful of names recur on
// every query, so cache the answer. Errors are deliberately not cached: a
// rejected name is rare and throwing is the expensive path anyway.
// One Map per dialect: a single Map keyed on `db + name` has to build that
// concatenated key on every call, which showed up as its own profile entry.
const COL_CACHE = { sqlite: new Map(), pg: new Map(), mysql: new Map(), duckdb: new Map() };
const COL_CACHE_MAX = 4096;

const Validate = {
    col: (name, db) => {
        if (!name || typeof name !== 'string') throw new Error(`Invalid column: ${name}`);
        const cache = COL_CACHE[db] || COL_CACHE.sqlite;
        const hit = cache.get(name);
        if (hit !== undefined) return hit;
        const out = Validate._col(name, db);
        if (cache.size >= COL_CACHE_MAX) cache.clear();
        cache.set(name, out);
        return out;
    },
    _col: (name, db) => {
        if (name && db === 'duckdb' && DUCKDB_FILE.test(name)) return name;
        // Fast path: a plain identifier with no dots or quotes. This is what
        // every column reference in a query looks like, and it is the single
        // hottest call in the builder.
        if (!name.includes('.') && !/[`"']/.test(name)) {
            if (!/^\w+$/.test(name)) throw new Error(`Invalid column: ${name}`);
            if (db === 'mysql' && MYSQL_RESERVED.has(name.toLowerCase())) return `\`${name}\``;
            // DuckDB rejects keywords as bare identifiers, so a field named `at`
            // or `order` must be double-quoted -- same idea as the MySQL branch
            // above, different quote character.
            if (db === 'duckdb' && DUCKDB_RESERVED.has(name.toLowerCase())) return `"${name}"`;
            return name;
        }
        // Idempotent: collection() pre-validates the table name and CRUD helpers
        // validate it again, so strip an existing quoting pair before validating.
        const strip = (s) => (s.length >= 2 && ((s.startsWith('`') && s.endsWith('`')) || (s.startsWith('"') && s.endsWith('"')))) ? s.slice(1, -1) : s;
        const p = name.split('.').map(strip);
        if (p.some(x => !x || !/^\w+$/.test(x))) throw new Error(`Invalid column: ${name}`);
        if (db === 'mysql') {
            return p.map((part) => MYSQL_RESERVED.has(part.toLowerCase()) ? `\`${part}\`` : part).join('.');
        }
        // Only the first segment is a real column; the rest index into JSON, so
        // quoting a later segment would change what DuckDB parses.
        if (db === 'duckdb' && DUCKDB_RESERVED.has(p[0].toLowerCase())) {
            p[0] = `"${p[0]}"`;
        }
        return p.join('.');
    },
    // An alias becomes an output column name, so it obeys exactly the same
    // rules as one: MySQL rejects a reserved word there just as it does in a
    // predicate. `$addFields: { double: ... }` is legal Mongo and legal in
    // sqlite/pg/duckdb, but `SELECT ... AS double` is a syntax error in MySQL 8.
    alias: (str, db) => {
        const name = String(str).replace(PATTERN.W, '_');
        if (db === 'mysql' && MYSQL_RESERVED.has(name.toLowerCase())) return `\`${name}\``;
        if (db === 'duckdb' && DUCKDB_RESERVED.has(name.toLowerCase())) return `"${name}"`;
        return name;
    },
    arr: (value, op) => { if (!Array.isArray(value)) throw new Error(`${op} requires array`); return value; },
    int: (v, op) => {
        const n = Number(v);
        if (!Number.isInteger(n) || n < 0) throw new Error(`${op} requires non-negative integer`);
        return n;
    },
};

// ============================================
// ESCAPE (~300 bytes)
// ============================================

// Escape the inside of a single-quoted SQL literal.
//
// Doubling quotes is enough for engines that follow the standard (SQLite,
// PostgreSQL, DuckDB, and MySQL in NO_BACKSLASH_ESCAPES mode). It is NOT enough
// for MySQL's default mode, where a backslash begins an escape sequence: the
// value `a\' OR 1=1 -- ` becomes 'a\'' OR 1=1 -- ', the backslash swallows the
// first doubled quote, and the literal closes early -- extracting a raw quote
// from user input. Doubling backslashes first restores the invariant that only
// `''` can close the literal. Every engine decodes `''` back to one quote, so
// the round-trip is unchanged elsewhere.
const quoteLiteral = (str, db) => {
    const q = str.indexOf("'") === -1 ? str : str.replace(/'/g, "''");
    if (db !== 'mysql' || q.indexOf('\\') === -1) return q;
    return q.replace(/\\/g, '\\\\');
};

const escape = (value, db = 'sqlite') => {
    if (value === null) return 'NULL';
    if (value === undefined) throw new Error('Cannot escape undefined');

    const t = typeof value;
    if (t === 'number' || t === 'bigint') {
        if (!isFinite(value)) throw new Error('Cannot escape non-finite number');
        return String(value);
    }

    if (t === 'boolean') return isPg(db) ? (value ? 'TRUE' : 'FALSE') : (value ? '1' : '0');

    if (value instanceof Date) {
        // toISOString() is ~8x more expensive than reading the UTC fields
        // directly, so build the string from parts for every dialect.
        const pad = (n) => (n < 10 ? '0' + n : n);
        const pad3 = (n) => (n < 10 ? '00' + n : n < 100 ? '0' + n : n);
        const yr = value.getUTCFullYear(), y = yr < 1000 ? String(yr).padStart(4, '0') : yr;
        const mo = pad(value.getUTCMonth() + 1), da = pad(value.getUTCDate());
        const h = pad(value.getUTCHours()), mi = pad(value.getUTCMinutes()), se = pad(value.getUTCSeconds());
        const ms = pad3(value.getUTCMilliseconds());
        const iso = `${y}-${mo}-${da}T${h}:${mi}:${se}.${ms}Z`;
        return db === 'mysql' ? `'${y}-${mo}-${da} ${h}:${mi}:${se}'` : isPg(db) ? `'${iso}'::timestamp` : `'${iso}'`;
    }

    if (isObject(value) || Array.isArray(value)) {
        const j = JSON.stringify(value);
        return db === 'duckdb' ? `'${quoteLiteral(j, db)}'::JSON`
            : isPg(db) ? `'${quoteLiteral(j, db)}'::jsonb`
                : `'${quoteLiteral(j, db)}'`;
    }

    // Fast path: the vast majority of strings contain no quote or backslash, so
    // skip the replace() allocations entirely.
    const str = String(value);
    const plain = str.indexOf("'") === -1 && str.indexOf('\\') === -1;
    return plain ? `'${str}'` : `'${quoteLiteral(str, db)}'`;
};

// ============================================
// JSON PATH UTILITIES (~800 bytes)
// ============================================

const jsonPath = (path, db = 'sqlite', castType) => {
    if (!path) return '';
    const [col, ...raw] = path.split('.');
    if (!raw.length) return Validate.col(col, db);
    // Validate before anything is interpolated. A segment that survives here is
    // safe in all four output shapes below (SQL string, pg array literal, and
    // the duckdb arrow chain), so the check is done once.
    const r = raw.map(jsonSeg);

    const a = r.join(',');
    const b = `$.${r.join('.').replace(PATTERN.NUM, '[$1]')}`;

    if (isPg(db)) {
        // `#>>` is Postgres-only syntax; DuckDB has no jsonb type and its `->>`
        // takes a single key, so chain the arrow operator per path segment.
        const x = db === 'duckdb' ? dGet(Validate.col(col, db), r) : `(${Validate.col(col, db)}::jsonb #>> '{${a}}')`;
        // Only these three ever produced a cast; `'text'` (expr()'s default)
        // must not add one, or pg output changes.
        return castType === 'numeric' || castType === 'int' || castType === 'boolean' ? `(${x})::${castType}` : x;
    }

    if (db === 'mysql') {
        const x = `JSON_UNQUOTE(JSON_EXTRACT(${Validate.col(col, db)}, '${b}'))`;
        return castType === 'numeric' ? `CAST(${x} AS DECIMAL(20,6))` :
            castType === 'int' ? `CAST(${x} AS SIGNED)` : x;
    }

    return `json_extract(${Validate.col(col, db)}, '${b}')`;
};

const jsonUpdate = (path, value, db, operation = 'set') => {
    const [col, ...raw] = path.split('.');
    if (!raw.length) return null;
    // Same rule as `jsonPath`: these segments are interpolated into string
    // literals by every branch below.
    const r = raw.map(jsonSeg);

    const c = Validate.col(col, db);
    const a = r.join(',');
    const b = `$.${r.join('.')}`;

    const buildVal = (v) => {
        if (v === null) return 'NULL';
        if (typeof v === 'object') {
            const j = JSON.stringify(v).replace(/'/g, "''");
            return isPg(db) ? `'${j}'::${db === 'duckdb' ? 'JSON' : 'jsonb'}` :
                db === 'mysql' ? `CAST('${j}' AS JSON)` : `json('${j}')`;
        }
        // to_jsonb() is polymorphic, so an untyped SQL literal ('Nice' from a
        // JS string) makes Postgres reject the statement with "could not
        // determine polymorphic type". Numbers/booleans carry their own type.
        return isPg(db) ? `to_jsonb(${escape(v, db)}${typeof v === 'string' ? '::text' : ''})` : escape(v, db);
    };

    const extract = {
        pg: `COALESCE((${c}::jsonb #>> '{${a}}')::numeric, ${operation === 'mul' ? 1 : 0})`,
        mysql: `COALESCE(JSON_EXTRACT(${c}, '${b}'), ${operation === 'mul' ? 1 : 0})`,
        sqlite: `COALESCE(json_extract(${c}, '${b}'), ${operation === 'mul' ? 1 : 0})`,
    };

    // DuckDB has neither jsonb_set nor the `#-` delete path operator, so nested
    // assignment is expressed as a merge: build the patch object that mirrors
    // the path and merge it in. `json_merge_patch` is RFC 7386, so a null in the
    // patch removes the key, and merging '{}' into a NULL column is a no-op.
    if (db === 'duckdb') {
        const k = operation === 'remove' ? 'NULL'
            : operation === 'inc' || operation === 'mul'
                ? `(COALESCE(${jsonPath(path, db, 'numeric')}, ${operation === 'mul' ? 1 : 0}) ${operation === 'inc' ? '+' : '*'} ${escape(value, db)})`
                : escape(value, db);
        return `${c} = json_merge_patch(COALESCE(${c}, '{}'::JSON), ${dObj(r, k)})::JSON`;
    }

    if (operation === 'remove') {
        return isPg(db) ? `${c} = ${c}::jsonb #- '{${a}}'` :
            db === 'mysql' ? `${c} = JSON_REMOVE(${c}, '${b}')` :
                `${c} = json_remove(${c}, '${b}')`;
    }

    if (operation === 'inc' || operation === 'mul') {
        const s = operation === 'inc' ? '+' : '*';
        const x = `${extract[db] || extract.sqlite} ${s} ${escape(value, db)}`;
        return isPg(db) ? `${c} = jsonb_set(${c}::jsonb, '{${a}}', to_jsonb(${x}), true)` :
            db === 'mysql' ? `${c} = JSON_SET(${c}, '${b}', ${x})` :
                `${c} = json_set(${c}, '${b}', ${x})`;
    }

    const jv = buildVal(value);
    return isPg(db) ? `${c} = jsonb_set(COALESCE(${c}::jsonb, '{}'::jsonb), '{${a}}', ${jv}, true)` :
        db === 'mysql' ? `${c} = JSON_SET(COALESCE(${c}, '{}'), '${b}', ${jv})` :
            `${c} = json_set(COALESCE(${c}, '{}'), '${b}', ${jv})`;
};

const batchJSONUpdate = (fields, db) => {
    const byCol = {}, reg = {};

    Object.entries(fields).forEach(([p, v]) => {
        if (p.includes('.')) {
            const [c] = p.split('.');
            if (!byCol[c]) byCol[c] = {};
            byCol[c][p] = v;
        } else {
            reg[p] = v;
        }
    });

    const upd = [];

    Object.entries(reg).forEach(([k, v]) => {
        upd.push(`${Validate.col(k, db)} = ${escape(v, db)}`);
    });

    Object.entries(byCol).forEach(([col, paths]) => {
        const entries = Object.entries(paths);

        if (entries.length === 1) {
            upd.push(jsonUpdate(entries[0][0], entries[0][1], db));
        } else if (db === 'duckdb') {
            // Several nested keys fold into ONE merge so the column is written
            // once; separate assignments would read the stale value each time.
            const patch = entries.map(([p, v]) => dObj(p.split('.').slice(1), escape(v, db)));
            upd.push(`${Validate.col(col, db)} = ${patch.reduce((x, o) => `json_merge_patch(${x}, ${o})`, `COALESCE(${Validate.col(col, db)}, '{}'::JSON)`) }::JSON`);
        } else if (db === 'sqlite' || db === 'mysql') {
            const fn = db === 'mysql' ? 'JSON_SET' : 'json_set';
            const pairs = entries.map(([p, v]) => {
                const jp = `$.${p.split('.').slice(1).map(jsonSeg).join('.')}`;
                const val = typeof v === 'object'
                    ? (db === 'mysql' ? `CAST('${JSON.stringify(v)}' AS JSON)` : db === 'sqlite' ? `json('${JSON.stringify(v)}')` : `'${JSON.stringify(v)}'::jsonb`)
                    : escape(v, db);
                return `'${jp}', ${val}`;
            }).join(', ');
            upd.push(`${Validate.col(col, db)} = ${fn}(COALESCE(${Validate.col(col, db)}, '{}'), ${pairs})`);
        } else {
            let x = `COALESCE(${Validate.col(col, db)}::jsonb, '{}'::jsonb)`;
            entries.forEach(([p, v]) => {
                const jp = p.split('.').slice(1).join(',');
                const val = typeof v === 'object'
                    ? `'${JSON.stringify(v)}'::jsonb`
                    : `to_jsonb(${escape(v, db)})`;
                x = `jsonb_set(${x}, '{${jp}}', ${val}, true)`;
            });
            upd.push(`${Validate.col(col, db)} = ${x}`);
        }
    });

    return upd;
};

// ============================================
// FILTER OPERATORS (~1 KB)
// ============================================

// `$ne` must also match rows where the column is NULL: MongoDB treats a null or
// missing value as "not equal to 10", while SQL's `!=` yields NULL and drops the
// row. `IS NULL OR !=` restores the MongoDB meaning. The other comparisons keep
// plain SQL semantics, which already agree (NULL never satisfies >, <, ...).
const compareOp = (op) => (v, db, F) => {
    if (v === null) return op === '=' ? 'IS NULL' : op === '!=' ? 'IS NOT NULL' : `${op} ${escape(v, db)}`;
    if (op === '!=') return `IS NULL OR ${F} != ${escape(v, db)}`;
    return `${op} ${escape(v, db)}`;
};

export const filterOps = {
    // Basic comparison
    $eq: compareOp('='),
    $ne: compareOp('!='),
    $gt: compareOp('>'),
    $gte: compareOp('>='),
    $lt: compareOp('<'),
    $lte: compareOp('<='),

    // Array
    //
    // MongoDB: $in matches when the field equals any member, and a `null` member
    // also matches documents where the field is absent. SQL has no absent column,
    // so NULL covers it. `IN (NULL)` is never true, so the null member has to be
    // hoisted into its own `IS NULL` branch.
    $in: (v, db, F) => {
        Validate.arr(v, '$in');
        F = F || '?';
        if (v.length === 0) return '= 1 AND 1 = 0';
        const hasNull = v.indexOf(null) !== -1;
        const rest = v.filter(x => x !== null);
        if (!hasNull) return `IN (${rest.map(x => escape(x, db)).join(', ')})`;
        if (!rest.length) return `${F} IS NULL`;
        return `(${F} IN (${rest.map(x => escape(x, db)).join(', ')}) OR ${F} IS NULL)`;
    },
    // $nin is "not any of these". MongoDB is null-safe here: a document whose
    // field is null (or missing) does NOT match $nin unless null is listed.
    // `NOT IN (10)` is never true for NULL, so the field must be tested first.
    $nin: (v, db, F) => {
        Validate.arr(v, '$nin');
        F = F || '?';
        if (v.length === 0) return '= 1 OR 1 = 1';
        const hasNull = v.indexOf(null) !== -1;
        const rest = v.filter(x => x !== null);
        if (hasNull) {
            // null is explicitly excluded, so only non-null values outside the
            // list match
            return rest.length ? `(${F} IS NOT NULL AND ${F} NOT IN (${rest.map(x => escape(x, db)).join(', ')}))` : `${F} IS NOT NULL`;
        }
        // NULL beats NOT IN (NULL), so a null value has to be matched explicitly:
        // MongoDB returns such documents because null != 10.
        return `(${F} IS NULL OR ${F} NOT IN (${rest.map(x => escape(x, db)).join(', ')}))`;
    },

    // String
    $like: (v, db) => `LIKE ${escape(v, db)}`,
    $ilike: (v, db) => isPg(db) ? `ILIKE ${escape(v, db)}` : `LIKE LOWER(${escape(v, db)})`,
    $nilike: (v, db) => isPg(db) ? `NOT ILIKE ${escape(v, db)}` : `NOT LIKE LOWER(${escape(v, db)})`,
    $nlike: (v, db) => `NOT LIKE ${escape(v, db)}`,
    $regex: (v, db, f) => {
        // `{ $regex, $options }` arrives wrapped so its flags travel with the
        // pattern; a bare RegExp carries its own ignoreCase.
        const r = v && v.$regex !== undefined ? v.$regex : v;
        const p = r instanceof RegExp ? r.source : String(r);
        if (p.length > 1000) { throw new Error('Regex pattern too long (max 1000 chars)'); }
        if (db === 'sqlite') {
            let like = p;
            if (p.startsWith('^') && p.endsWith('$')) like = p.slice(1, -1);
            else if (p.startsWith('^')) like = p.slice(1) + '%';
            else if (p.endsWith('$')) like = '%' + p.slice(0, -1);
            else like = '%' + p.replace(/\.\*/g, '') + '%';
            const lhs = f ? f : Validate.col('name', db);
            return `LIKE ${escape(like, db)}`;
        }
        // DuckDB has no infix pattern operator; it exposes regexp_matches()
        // with an optional flags argument.
        if (db === 'duckdb') {
            const i = (r instanceof RegExp ? r.ignoreCase : false) || String(v.$options || '').includes('i');
            return `regexp_matches(${f}, ${escape(p, db)}${i ? ", 'i'" : ''})`;
        }
        return (isPg(db) ? '~' : 'REGEXP') + ` ${escape(p, db)}`;
    },

    // Existence
    // A relational column always exists, so "not set" is encoded as NULL.
    // $exists:true therefore means "has a value" and $exists:false means
    // "is NULL" -- the closest faithful translation available.
    $exists: (v) => (v ? 'IS NOT NULL' : 'IS NULL'),

    // Range
    $between: (v, db) => {
        if (!Array.isArray(v) || v.length !== 2) throw new Error('$between requires [min, max]');
        return `BETWEEN ${escape(v[0], db)} AND ${escape(v[1], db)}`;
    },

    // Modulo
    $mod: (v, db) => {
        if (!Array.isArray(v) || v.length !== 2) throw new Error('$mod requires [divisor, remainder]');
        return `% ${v[0]} = ${v[1]}`;
    },
};

// ============================================
// EXPRESSION OPERATORS (~2 KB)
// ============================================

export const exprOps = {
    // Arithmetic
    $add: (a, c) => `(${a.map(x => c.expr(x)).join(' + ')})`,
    $subtract: (a, c) => `(${a.map(x => c.expr(x)).join(' - ')})`,
    $multiply: (a, c) => `(${a.map(x => c.expr(x)).join(' * ')})`,
    $divide: (a, c) => `(${c.expr(a[0])} * 1.0 / NULLIF(${c.expr(a[1])}, 0))`,
    $mod: (a, c) => `(${c.expr(a[0])} % ${c.expr(a[1])})`,
    $abs: (a, c) => `ABS(${c.expr(a[0])})`,
    $ceil: (a, c) => `CEIL(${c.expr(a[0])})`,
    $floor: (a, c) => `FLOOR(${c.expr(a[0])})`,
    $round: (a, c) => {
        const n = c.expr(a[0]);
        const p = a[1] !== undefined ? c.expr(a[1]) : 0;
        return `ROUND(${n}, ${p})`;
    },
    $pow: (a, c) => `POWER(${c.expr(a[0])}, ${c.expr(a[1])})`,
    $sqrt: (a, c) => `SQRT(${c.expr(a[0])})`,

    // String
    $concat: (a, c) => {
        const x = a.map(v => c.expr(v));
        return isPg(c.db) || c.db === 'mysql' ? `CONCAT(${x.join(', ')})` : `(${x.join(' || ')})`;
    },
    $upper: (a, c) => `UPPER(${c.expr(a[0])})`,
    $lower: (a, c) => `LOWER(${c.expr(a[0])})`,
    $substr: (a, c) => {
        const s = c.expr(a[0]);
        // MongoDB $substr is 0-based; SQL SUBSTRING is 1-based.
        const st = `(${c.expr(a[1])} + 1)`;
        const l = a[2] !== undefined ? c.expr(a[2]) : null;
        return l ? `SUBSTRING(${s}, ${st}, ${l})` : `SUBSTRING(${s}, ${st})`;
    },
    $trim: (a, c) => `TRIM(${c.expr(a[0])})`,
    $ltrim: (a, c) => `LTRIM(${c.expr(a[0])})`,
    $rtrim: (a, c) => `RTRIM(${c.expr(a[0])})`,
    $strLen: (a, c) => `LENGTH(${c.expr(a[0])})`,
    $replace: (a, c) => `REPLACE(${c.expr(a[0])}, ${c.expr(a[1])}, ${c.expr(a[2])})`,

    // Aggregates
    $sum: (a, c) => a[0] === 1 ? 'COUNT(*)' : `SUM(${c.expr(a[0])})`,
    $avg: (a, c) => {
        const x = `AVG(${c.expr(a[0])})`;
        return c.db === 'mysql' ? `CAST(${x} AS DOUBLE)` : x;
    },
    // SQLite has multi-arg MIN/MAX but no LEAST/GREATEST scalars.
    $min: (a, c) => a.length === 1 ? `MIN(${c.expr(a[0])})` : c.db === 'sqlite' ? `MIN(${a.map(x => c.expr(x)).join(', ')})` : `LEAST(${a.map(x => c.expr(x)).join(', ')})`,
    $max: (a, c) => a.length === 1 ? `MAX(${c.expr(a[0])})` : c.db === 'sqlite' ? `MAX(${a.map(x => c.expr(x)).join(', ')})` : `GREATEST(${a.map(x => c.expr(x)).join(', ')})`,
    $count: () => 'COUNT(*)',
    $stdDevPop: (a, c) => `STDDEV_POP(${c.expr(a[0])})`,
    $stdDevSamp: (a, c) => `STDDEV_SAMP(${c.expr(a[0])})`,

    // Comparison
    $eq: (a, c) => `(${c.expr(a[0])} = ${c.expr(a[1])})`,
    $ne: (a, c) => `(${c.expr(a[0])} <> ${c.expr(a[1])})`,
    $gt: (a, c) => `(${c.expr(a[0])} > ${c.expr(a[1])})`,
    $gte: (a, c) => `(${c.expr(a[0])} >= ${c.expr(a[1])})`,
    $lt: (a, c) => `(${c.expr(a[0])} < ${c.expr(a[1])})`,
    $lte: (a, c) => `(${c.expr(a[0])} <= ${c.expr(a[1])})`,
    $cmp: (a, c) => {
        const x = c.expr(a[0]);
        const y = c.expr(a[1]);
        return `CASE WHEN ${x} < ${y} THEN -1 WHEN ${x} > ${y} THEN 1 ELSE 0 END`;
    },

    // Array
    $in: (a, c) => {
        if (a.length !== 2 || !Array.isArray(a[1])) throw new Error('$in requires [value, array]');
        return `(${c.expr(a[0])} IN (${a[1].map(x => c.expr(x)).join(', ')}))`;
    },
    $nin: (a, c) => {
        if (a.length !== 2 || !Array.isArray(a[1])) throw new Error('$nin requires [value, array]');
        return `(${c.expr(a[0])} NOT IN (${a[1].map(x => c.expr(x)).join(', ')}))`;
    },
    $size: (a, c) => {
        const f = c.expr(a[0]);
        // len() returns the character count of the *serialised* text ("[\"x\",\"y\"]"
        // is 9), not the number of elements. json_array_length is the right tool.
        return c.db === 'duckdb' ? `json_array_length(${f}::JSON)` :
            isPg(c.db) ? `jsonb_array_length(${f}::jsonb)` :
            c.db === 'mysql' ? `JSON_LENGTH(${f})` :
                `json_array_length(${f})`;
    },

    // Logical
    $and: (a, c) => `(${a.map(x => c.expr(x)).join(' AND ')})`,
    $or: (a, c) => `(${a.map(x => c.expr(x)).join(' OR ')})`,
    $not: (a, c) => `(NOT ${c.expr(a[0])})`,

    // Conditional
    $cond: (a, c) => {
        if (a.length !== 3) throw new Error('$cond requires [condition, then, else]');
        return `CASE WHEN ${c.expr(a[0])} THEN ${c.expr(a[1])} ELSE ${c.expr(a[2])} END`;
    },
    $ifNull: (a, c) => `COALESCE(${c.expr(a[0])}, ${c.expr(a[1])})`,
    $switch: (a, c) => {
        const cfg = a[0];
        if (!cfg?.branches || !Array.isArray(cfg.branches)) {
            throw new Error('$switch requires {branches: [...], default: ...}');
        }
        const b = cfg.branches.map(x => {
            if (!x.case || !x.then) throw new Error('Branch needs {case, then}');
            return `WHEN ${c.expr(x.case)} THEN ${c.expr(x.then)}`;
        }).join(' ');
        const def = cfg.default !== undefined ? c.expr(cfg.default) : 'NULL';
        return `CASE ${b} ELSE ${def} END`;
    },
    $exists: (a, c) => {
        if (a.length !== 2) throw new Error('$exists requires [field, boolean]');
        return `(${c.expr(a[0])} ${a[1] ? 'IS NOT NULL' : 'IS NULL'})`;
    },

    // Date/Time
    $year: (a, c) => {
        const d = c.expr(a[0]);
        return isPg(c.db) ? `EXTRACT(YEAR FROM ${d})` :
            c.db === 'mysql' ? `YEAR(${d})` :
                `CAST(strftime('%Y', ${d}) AS INTEGER)`;
    },
    $month: (a, c) => {
        const d = c.expr(a[0]);
        return isPg(c.db) ? `EXTRACT(MONTH FROM ${d})` :
            c.db === 'mysql' ? `MONTH(${d})` :
                `CAST(strftime('%m', ${d}) AS INTEGER)`;
    },
    $dayOfMonth: (a, c) => {
        const d = c.expr(a[0]);
        return isPg(c.db) ? `EXTRACT(DAY FROM ${d})` :
            c.db === 'mysql' ? `DAY(${d})` :
                `CAST(strftime('%d', ${d}) AS INTEGER)`;
    },
    $dayOfWeek: (a, c) => {
        const d = c.expr(a[0]);
        return isPg(c.db) ? `EXTRACT(DOW FROM ${d}) + 1` :
            c.db === 'mysql' ? `DAYOFWEEK(${d})` :
                `CAST(strftime('%w', ${d}) AS INTEGER) + 1`;
    },
    $hour: (a, c) => {
        const d = c.expr(a[0]);
        return isPg(c.db) ? `EXTRACT(HOUR FROM ${d})` :
            c.db === 'mysql' ? `HOUR(${d})` :
                `CAST(strftime('%H', ${d}) AS INTEGER)`;
    },
    $minute: (a, c) => {
        const d = c.expr(a[0]);
        return isPg(c.db) ? `EXTRACT(MINUTE FROM ${d})` :
            c.db === 'mysql' ? `MINUTE(${d})` :
                `CAST(strftime('%M', ${d}) AS INTEGER)`;
    },
    $second: (a, c) => {
        const d = c.expr(a[0]);
        return isPg(c.db) ? `EXTRACT(SECOND FROM ${d})` :
            c.db === 'mysql' ? `SECOND(${d})` :
                `CAST(strftime('%S', ${d}) AS INTEGER)`;
    },
    $week: (a, c) => {
        const d = c.expr(a[0]);
        return isPg(c.db) ? `EXTRACT(WEEK FROM ${d})` :
            c.db === 'mysql' ? `WEEK(${d})` :
                `CAST(strftime('%W', ${d}) AS INTEGER)`;
    },

    // Type conversion
    $toString: (a, c) => c.db === 'mysql' ? `CAST(${c.expr(a[0])} AS CHAR)` : `CAST(${c.expr(a[0])} AS TEXT)`,
    $toInt: (a, c) => c.db === 'mysql' ? `CAST(${c.expr(a[0])} AS SIGNED)` : `CAST(${c.expr(a[0])} AS INTEGER)`,
    $toDouble: (a, c) => {
        const x = c.expr(a[0]);
        return isPg(c.db) ? `CAST(${x} AS DOUBLE PRECISION)` :
            c.db === 'mysql' ? `CAST(${x} AS DECIMAL(20,6))` :
                `CAST(${x} AS REAL)`;
    },
    $toBool: (a, c) => c.db === 'mysql' ? `IF(${c.expr(a[0])}, 1, 0)` : `CAST(${c.expr(a[0])} AS BOOLEAN)`,
    $toDate: (a, c) => c.db === 'sqlite' ? `datetime(${c.expr(a[0])})` : c.db === 'mysql' ? `CAST(${c.expr(a[0])} AS DATETIME)` : `CAST(${c.expr(a[0])} AS TIMESTAMP)`,

    // Literal
    $literal: (a) => escape(a[0]),
};

// ============================================
// UPDATE OPERATORS (~800 bytes)
// ============================================

export const updateOps = {
    $set: (f, db) => batchJSONUpdate(f, db),

    $inc: (f, db) => Object.entries(f).map(([k, v]) =>
        k.includes('.') ? jsonUpdate(k, v, db, 'inc') : `${Validate.col(k, db)} = ${Validate.col(k, db)} + ${escape(v, db)}`
    ),

    $mul: (f, db) => Object.entries(f).map(([k, v]) =>
        k.includes('.') ? jsonUpdate(k, v, db, 'mul') : `${Validate.col(k, db)} = ${Validate.col(k, db)} * ${escape(v, db)}`
    ),

    $min: (f, db) => Object.entries(f).map(([k, v]) => {
        const field = k.includes('.') ? jsonPath(k, db, 'numeric') : Validate.col(k, db);
        const fn = db === 'sqlite' ? 'MIN' : 'LEAST';
        return k.includes('.') ? jsonUpdate(k, v, db) : `${field} = ${fn}(${field}, ${escape(v, db)})`;
    }),

    $max: (f, db) => Object.entries(f).map(([k, v]) => {
        const field = k.includes('.') ? jsonPath(k, db, 'numeric') : Validate.col(k, db);
        const fn = db === 'sqlite' ? 'MAX' : 'GREATEST';
        return k.includes('.') ? jsonUpdate(k, v, db) : `${field} = ${fn}(${field}, ${escape(v, db)})`;
    }),

    $unset: (f, db) => Object.keys(f).map(k =>
        k.includes('.') ? jsonUpdate(k, null, db, 'remove') : `${Validate.col(k, db)} = NULL`
    ),

    $currentDate: (f, db) => {
        const now = isPg(db) ? 'CURRENT_TIMESTAMP' : db === 'mysql' ? 'NOW()' : "datetime('now')";
        return Object.entries(f).map(([k, spec]) => {
            const val = (isObject(spec) && spec.$type === 'timestamp') ? now : now;
            return k.includes('.') ? jsonUpdate(k, val, db) : `${Validate.col(k, db)} = ${val}`;
        });
    },

    $rename: (f, db) => {
        return Object.entries(f).flatMap(([old, neu]) => {
            if (old.includes('.') || neu.includes('.')) {
                throw new Error('$rename for JSON fields not supported');
            }
            const o = Validate.col(old, db);
            const n = Validate.col(neu, db);
            return [`${n} = ${o}`, `${o} = NULL`];
        });
    },
};

// ============================================
// STAGE HANDLERS (~2 KB)
// ============================================

export const stageHandlers = {
    $match: (a, s, db, h) => {
        const frag = h.filter(a, db);
        if (s.groupBy) {
            const havingFrag = h.replace(frag, s.aggExprs);
            s.having.push(havingFrag);
        } else {
            s.where.push(frag);
        }
    },

    $project: (a, s, db, h) => {
        h.applyWhere();

        const cols = Object.entries(a).map(([k, v]) => {
            const alias = Validate.alias(k, db);

            if (v === 1 || v === true) {
                const f = k.includes('.') ? jsonPath(k, db) : Validate.col(k, db);
                return `${f} AS ${alias}`;
            } else if (v === 0 || v === false) {
                return null;
            } else if (isObject(v) || is$(v)) {
                const x = h.expr(v, db);
                s.aggExprs[alias] = x;
                return `${x} AS ${alias}`;
            } else {
                return `${escape(v, db)} AS ${alias}`;
            }
        }).filter(Boolean);

        s.sql = `SELECT ${cols.join(', ')} FROM ${h.wrap(s.sql)}`;
    },

    $addFields: (a, s, db, h) => {
        h.applyWhere();

        const existing = s.groupBy ? Object.keys(s.aggExprs).map(k => `${k} AS ${k}`) : ['*'];
        const newFields = Object.entries(a).map(([k, v]) => {
            const x = h.expr(v, db);
            const alias = Validate.alias(k, db);
            s.aggExprs[alias] = x;
            return `${x} AS ${alias}`;
        });

        const all = existing[0] === '*' ? ['*', ...newFields] : [...existing, ...newFields];
        s.sql = `SELECT ${all.join(', ')} FROM ${h.wrap(s.sql)}`;
    },

    $set: (a, s, db, h) => stageHandlers.$addFields(a, s, db, h),

    $group: (a, s, db, h) => {
        h.applyWhere();

        let id = null, grp = null;

        if (a._id === null) {
            id = null;
            grp = null;
        } else if (isObject(a._id) && !is$(a._id)) {
            const parts = [], groups = [];
            for (const k in a._id) {
                const x = h.expr(a._id[k], db);
                parts.push(`${x} AS ${Validate.alias(k, db)}`);
                groups.push(x);
            }
            id = parts.join(', ');
            grp = groups.join(', ');
        } else {
            // Compile the group key once: it was previously evaluated twice,
            // once for the SELECT list and again for GROUP BY.
            grp = h.expr(a._id, db);
            id = `${grp} AS _id`;
        }

        s.aggExprs = {};
        // One pass, no intermediate arrays: this is the hottest loop in the
        // aggregate builder.
        const parts = id ? [id] : [];
        for (const k in a) {
            if (k === '_id') continue;
            const x = h.expr(a[k], db);
            const alias = Validate.alias(k, db);
            s.aggExprs[alias] = x;
            parts.push(`${x} AS ${alias}`);
        }

        s.sql = `SELECT ${parts.join(', ')} FROM ${h.wrap(s.sql)}`;
        s.groupBy = grp;
    },

    $sort: (a, s, db) => {
        const clauses = Object.entries(a).map(([k, ord]) => {
            // When the field was produced by an earlier $project/$addFields/$group
            // stage, sort by its output alias: the raw expression may reference
            // columns that the wrapping sub-select no longer exposes.
            const f = s.aggExprs[k] !== undefined
                ? Validate.alias(k, db)
                : (k.includes('.') ? jsonPath(k, db) : Validate.col(k, db));
            return `${f} ${ord === 1 || ord === 'asc' ? 'ASC' : 'DESC'}`;
        }).join(', ');
        s.order = ` ORDER BY ${clauses}`;
    },

    $limit: (a, s) => s.limit = ` LIMIT ${Validate.int(a, '$limit')}`,

    $skip: (a, s, db) => {
        // SQLite (and only SQLite) rejects `OFFSET` without a `LIMIT`; -1 is
        // its documented "no limit". The FindQuery path had the same fix.
        s.offset = ` OFFSET ${Validate.int(a, '$skip')}`;
        // OFFSET requires LIMIT on sqlite and mysql; see the FindQuery path.
        if (!s.limit) {
            if (db === 'sqlite') s.limit = ' LIMIT -1';
            else if (db === 'mysql') s.limit = ' LIMIT 18446744073709551615';
        }
    },

    $count: (a, s, db, h) => {
        h.applyWhere();
        s.sql = `SELECT COUNT(*) AS ${Validate.alias(a, db)} FROM ${h.wrap(s.sql)}`;
        s.order = s.limit = s.offset = '';
        s.aggExprs = {};
    },

    $sample: (a, s, db, h) => {
        h.applyWhere();

        const size = Validate.int(a.size, '$sample');
        const randFn = isPg(db) ? 'RANDOM()' : db === 'mysql' ? 'RAND()' : 'RANDOM()';

        s.sql = `SELECT * FROM ${h.wrap(s.sql)} ORDER BY ${randFn} LIMIT ${size}`;
        s.order = '';
        s.limit = '';
        s.offset = '';
    },

    $sortByCount: (a, s, db, h) => {
        h.applyWhere();
        const x = h.expr(a, db);

        s.sql = `SELECT ${x} AS _id, COUNT(*) AS count FROM ${h.wrap(s.sql)}`;
        s.groupBy = x;
        s.order = ' ORDER BY count DESC';
        s.aggExprs = { count: 'COUNT(*)' };
    },

    $bucket: (a, s, db, h) => {
        const { groupBy, boundaries, default: def, output } = a;

        if (!boundaries || !Array.isArray(boundaries)) {
            throw new Error('$bucket requires boundaries array');
        }

        h.applyWhere();

        const x = h.expr(groupBy, db);

        // A CASE must yield one type. When `default` is a string and the
        // boundaries are numbers the branches disagree, and PostgreSQL / DuckDB
        // reject the statement outright ("could not convert string 'other' to
        // INT32"). Cast every branch to the group key's own type so the bucket
        // key stays comparable; SQLite is dynamically typed and ignores it.
        const asKeyType = (expr) => {
            const typed = typeof def === 'string' && boundaries.every((b) => typeof b === 'number');
            if (!typed) return expr;
            return db === 'pg' ? `CAST(${expr} AS TEXT)`
                : db === 'duckdb' ? `CAST(${expr} AS VARCHAR)`
                    : db === 'mysql' ? `CAST(${expr} AS CHAR)`
                        : `CAST(${expr} AS TEXT)`;
        };

        let caseExpr = 'CASE ';
        for (let i = 0; i < boundaries.length - 1; i++) {
            caseExpr += `WHEN ${x} >= ${boundaries[i]} AND ${x} < ${boundaries[i + 1]} THEN ${asKeyType(boundaries[i])} `;
        }
        if (def) caseExpr += `ELSE ${asKeyType(escape(def, db))} `;
        caseExpr += 'END';

        const outFields = output ? Object.entries(output).map(([k, v]) => {
            return `${h.expr(v, db)} AS ${Validate.alias(k, db)}`;
        }).join(', ') : '';

        s.sql = `SELECT ${caseExpr} AS _id, COUNT(*) AS count${outFields ? ', ' + outFields : ''} FROM ${h.wrap(s.sql)}`;
        s.groupBy = caseExpr;
    },
};

// ============================================
// QUERY BUILDER FACTORY (~4 KB)
// ============================================

export const createQueryBuilder = (config = {}) => {
    // Shallow-copy the tables. `extend.*` used to Object.assign straight into
    // the caller's object, so registering a custom operator through the default
    // builder rewrote the *exported* filterOps/exprOps/updateOps/stageHandlers.
    // Every other builder -- and every later user of the module -- then saw the
    // override. (mixed.spec.js replaced $round with a 1-arg version and silently
    // broke ROUND(x, n) everywhere else in the same process.) Copy once so the
    // default builder's extensions stay local to it.
    const fOps = { ...(config.filterOps || {}) };
    const eOps = { ...(config.exprOps || {}) };
    const uOps = { ...(config.updateOps || {}) };
    const sOps = { ...(config.stageHandlers || {}) };
    const debug = config.debug || false;

    const logQuery = (sql, params = {}) => {
        if (debug) {
            console.log('[SQL Query]', sql);
            console.log('[Parameters]', JSON.stringify(params, null, 1));
        }
    };

    // FILTER
    const filter = (q, db = 'sqlite') => {
        if (!isObject(q)) return q;

        const out = [];
        for (const k in q) {
            const v = q[k];
            if (k.charCodeAt(0) === 36) {   // '$' — cheaper than startsWith
                if (k === '$and' || k === '$or') {
                    Validate.arr(v, k);
                    const op = k === '$and' ? 'AND' : 'OR';
                    out.push(`(${v.map(x => filter(x, db)).join(` ${op} `)})`);
                    continue;
                }
                if (k === '$nor') {
                    Validate.arr(v, k);
                    out.push(`NOT (${v.map(x => filter(x, db)).join(' OR ')})`);
                    continue;
                }
                // MongoDB's $not also matches documents where the field is null
                // or absent -- it is "not matching the predicate", not SQL
                // three-valued negation. `NOT (n > 5)` drops NULL rows entirely.
                if (k === '$not') {
                    const inner = filter(v, db);
                    out.push(`NOT (${inner})`);
                    continue;
                }
                if (k === '$expr') { out.push(expr(v, db)); continue; }
                throw new Error(`Unknown filter operator: ${k}`);
            }

            const isJson = k.indexOf('.') !== -1;
            const f = isJson ? jsonPath(k, db) : Validate.col(k, db);

            if (isObject(v)) {
                // `$options` is a DuckDB-only modifier; every other dialect never
                // accepted it, so leave their behaviour (and their errors) alone.
                const opt = db === 'duckdb' && v.$options !== undefined;
                // A plain loop, not entries().filter().map(): this runs once per
                // predicate field and the two intermediate arrays showed up as
                // the hottest allocation in the profiler.
                const conds = [];
                for (const op in v) {
                    if (opt && op === '$options') continue;
                    const val = v[op];
                    // `$exists` asks whether the path holds a value, so it
                    // compares against NULL -- casting the path to the operand's
                    // type is pointless and actively wrong for a boolean operand:
                    // `(profile->>'score')::boolean` makes DuckDB raise
                    // "Could not convert string '90' to BOOL" and Postgres
                    // reject the same statement.
                    const castType = op === '$exists' ? undefined
                        : typeof val === 'number' ? 'numeric'
                        : typeof val === 'boolean' ? 'boolean' : undefined;
                    const f2 = isJson && castType ? jsonPath(k, db, castType) : f;
                    if (op === '$not' && isObject(val)) {
                        let inner = '';
                        for (const op2 in val) {
                            if (!fOps[op2]) throw new Error(`Unknown operator: ${op2}`);
                            const part = fOps[op2](val[op2], db, f2);
                            // $in/$nin return a self-contained predicate that
                            // already names the field; prefixing them again
                            // produced `n (n IS NULL OR ...)`.
                            const qualified = part.startsWith(`${f2} `) || part.startsWith(`(${f2} `);
                            inner += (inner ? ' AND ' : '') + (qualified ? part : `${f2} ${part}`);
                        }
                        // MongoDB's $not is "does not match this predicate" and
                        // therefore INCLUDES documents whose field is null or
                        // absent. SQL's `NOT (n > 5)` is NULL for a null column
                        // and silently drops those rows, so the null case has to
                        // be admitted explicitly.
                        //
                        // The exception is an inner $nin: it already matches null
                        // values (null != 5), so negating it must not re-admit
                        // them -- `$not{$nin:[5]}` excludes null rows in MongoDB.
                        const admitsNull = !Object.prototype.hasOwnProperty.call(val, '$nin');
                        conds.push(admitsNull ? `(${f2} IS NULL OR NOT (${inner}))` : `NOT (${inner})`);
                        continue;
                    }
                    const fn = fOps[op];
                    if (!fn) throw new Error(`Unknown operator: ${op}`);
                    // $exists asks whether the FIELD is present. A SQL column
                    // always exists, so NULL is the only available stand-in for
                    // "not set" -- IS NOT NULL is what MongoDB's present-and-
                    // non-null cases look like in a relational row. (Emitting
                    // `1 = 1` matched every row, including documents that never
                    // had the field at all.)
                    // DuckDB needs the pattern wrapped with its flags, and its
                    // regexp_matches() is a whole predicate (no field prefix).
                    if (op === '$regex' && db === 'duckdb') { conds.push(fn({ $regex: val, $options: v.$options }, db, f2)); continue; }
                    if (op === '$ilike' || op === '$nilike') {
                        conds.push(isPg(db) ? `${f} ${fn(val, db)}` : `LOWER(${f}) ${fn(val, db)}`);
                        continue;
                    }
                    const cond = fn(val, db, f2);
                    // Operators return either a bare comparison fragment that
                    // needs the field prepended (`> 5`, `IS NULL`), or a complete
                    // predicate that already names the field (all of $in/$nin).
                    // Test for the field as a whole token: `n` must not match a
                    // predicate that merely starts with the word `NOT`.
                    const qualified = cond.startsWith(`${f2} `) || cond.startsWith(`(${f2} `);
                    conds.push(qualified ? cond : `${f2} ${cond}`);
                }
                out.push(conds.length > 1 ? `(${conds.join(' AND ')})` : conds[0]);
                continue;
            }

            // { field: null } is MongoDB's "equals null", which also matches a
            // missing field. SQL needs IS NULL for that; `= NULL` is never true.
            if (v === null) { out.push(`${f} IS NULL`); continue; }
            const castType = typeof v === 'number' ? 'numeric' : typeof v === 'boolean' ? 'boolean' : undefined;
            const f2 = isJson && castType ? jsonPath(k, db, castType) : f;
            out.push(`${f2} = ${escape(v, db)}`);
        }
        return out.join(' AND ');
    };

    // EXPRESSION
    const expr = (x, db = 'sqlite', id = false, cast = 'text') => {
        if (is$(x)) {
            const v = x.slice(1);
            return v.includes('.') ? jsonPath(v, db, cast) : Validate.col(v, db);
        }

        if (isObject(x)) {
            const op = Object.keys(x)[0], args = x[op];
            if (!eOps[op]) throw new Error(`Unknown expression operator: ${op}`);
            const ctx = { db, expr: (e, i, c) => expr(e, db, i, c) };
            return eOps[op](Array.isArray(args) ? args : [args], ctx);
        }

        if (typeof x === 'string') {
            // A dotted string is a JSON path only when its leading segment is a
            // real identifier (`a.b`). Otherwise it is a literal: `'2.5'` and
            // `'v1.2'` were previously shredded into json_extract(2, '$.5').
            return x.includes('.') && /^[A-Za-z_]\w*\./.test(x) ? jsonPath(x, db, cast) :
                id ? Validate.col(x, db) : escape(x, db);
        }

        return escape(x, db);
    };

    // AGGREGATE
    const aggregate = (pipeline) => (table, db = 'sqlite') => {
        Validate.arr(pipeline, 'aggregate');

        let s = {
            sql: `SELECT * FROM ${Validate.col(table, db)}`,
            where: [],
            having: [],
            groupBy: null,
            aggExprs: {},
            order: '',
            limit: '',
            offset: '',
            counter: 0,
        };

        const wrap = (sql) => `(${sql}) AS t${++s.counter}`;

        const applyWhere = () => {
            if (s.where.length) {
                s.sql += ` WHERE ${s.where.join(' AND ')}`;
                s.where = [];
            }
        };

        const replace = (str, map) => {
            let r = str;
            Object.entries(map)
                .sort((a, b) => b[0].length - a[0].length)
                .forEach(([k, v]) => {
                    r = r.replace(new RegExp(`\\b${k}\\b`, 'g'), v);
                });
            return r;
        };

        const h = { wrap, applyWhere, replace, filter, expr };

        pipeline.forEach((stage, i) => {
            if (!isObject(stage)) throw new Error(`Stage ${i} must be an object`);
            const op = Object.keys(stage)[0];
            if (!sOps[op]) throw new Error(`Unknown pipeline operator: ${op}`);
            sOps[op](stage[op], s, db, h);
        });

        let sql = s.sql;
        if (s.where.length) sql += ` WHERE ${s.where.join(' AND ')}`;
        if (s.groupBy) sql += ` GROUP BY ${s.groupBy}`;
        if (s.having.length) sql += ` HAVING ${s.having.join(' AND ')}`;
        sql += `${s.order}${s.limit}${s.offset}`;

        logQuery(sql, { table, db, pipeline });

        return sql.trim();
    };

    // CRUD OPERATIONS
    const insertMany = (table, docs, db = 'sqlite', options = {}) => {
        Validate.arr(docs, 'insertMany');
        if (docs.length === 0) throw new Error('insertMany requires at least one document');

        // Collect the union of keys in first-seen order without flatMap()+Set:
        // both allocate a throwaway array per document.
        const allKeys = [];
        const seen = new Set();
        for (let i = 0; i < docs.length; i++) {
            for (const k in docs[i]) {
                if (!seen.has(k)) { seen.add(k); allKeys.push(k); }
            }
        }
        if (allKeys.length === 0) throw new Error('Documents must have at least one field');

        let columns = '';
        for (let i = 0; i < allKeys.length; i++) columns += (i ? ', ' : '') + Validate.col(allKeys[i], db);

        // Build the VALUES list by appending into one buffer. The previous
        // nested map()+join() allocated an array of escaped cells for every
        // single row, which dominated bulk-insert time.
        const nk = allKeys.length;
        let rows = '';
        for (let r = 0; r < docs.length; r++) {
            const doc = docs[r];
            rows += r ? ', (' : '(';
            for (let i = 0; i < nk; i++) {
                const k = allKeys[i];
                // hasOwnProperty, not `!== undefined`: an inherited property
                // would otherwise be read into the INSERT, and an explicit
                // `undefined` must still throw (escape() rejects it).
                rows += (i ? ', ' : '') + (Object.prototype.hasOwnProperty.call(doc, k) ? escape(doc[k], db) : 'NULL');
            }
            rows += ')';
        }

        let sql = `INSERT INTO ${Validate.col(table, db)} (${columns}) VALUES ${rows}`;

        if (isPg(db) && options.returning) {
            const ret = Array.isArray(options.returning) ? options.returning.map((k) => Validate.col(k, db)).join(', ') : '*';
            sql += ` RETURNING ${ret}`;
        }

        logQuery(sql, { table, db, docs, options });

        return sql;
    };

    const updateMany = (table, query, update, db = 'sqlite', options = {}) => {
        if (!isObject(update)) throw new Error('Update must be an object');

        const setClauses = [];

        Object.entries(update).forEach(([op, fields]) => {
            if (is$(op)) {
                if (!uOps[op]) throw new Error(`Unknown update operator: ${op}`);
                const result = uOps[op](fields, db);
                setClauses.push(...(Array.isArray(result) ? result : [result]));
            } else {
                const k = op.includes('.') ? op : Validate.col(op, db);
                setClauses.push(op.includes('.')
                    ? jsonUpdate(op, fields, db)
                    : `${k} = ${escape(fields, db)}`
                );
            }
        });

        if (setClauses.length === 0) throw new Error('Update requires at least one operation');

        let sql = `UPDATE ${Validate.col(table, db)} SET ${setClauses.join(', ')}`;

        if (query && Object.keys(query).length > 0) {
            sql += ` WHERE ${filter(query, db)}`;
        }

        if (isPg(db) && options.returning) {
            const ret = Array.isArray(options.returning) ? options.returning.map((k) => Validate.col(k, db)).join(', ') : '*';
            sql += ` RETURNING ${ret}`;
        }

        logQuery(sql, { table, db, options });

        return sql;
    };

    const deleteMany = (table, query, db = 'sqlite', options = {}) => {
        let sql = `DELETE FROM ${Validate.col(table, db)}`;

        if (query && Object.keys(query).length > 0) {
            sql += ` WHERE ${filter(query, db)}`;
        } else if (!options.allowDeleteAll) {
            throw new Error('deleteMany requires a filter or allowDeleteAll option');
        }

        if (isPg(db) && options.returning) {
            const ret = Array.isArray(options.returning) ? options.returning.map((k) => Validate.col(k, db)).join(', ') : '*';
            sql += ` RETURNING ${ret}`;
        }

        logQuery(sql, { table, db, options });

        return sql;
    };

    // FIND QUERY CLASS
    class FindQuery {
        constructor(table, query, projection, db) {
            this.table = table;
            this.query = query;
            this.db = db;
            this._fields = null;
            this._sort = '';
            this._sortObj = null;
            this._skip = '';
            this._limit = '';
            this._distinct = false;

            if (projection) this.select(projection);
        }

        select(proj) {
            if (isObject(proj)) {
                const inc = Object.entries(proj)
                    .filter(([_, v]) => v === 1 || v === true)
                    .map(([k]) => k.includes('.') ? jsonPath(k, this.db) : Validate.col(k, this.db));

                const comp = Object.entries(proj)
                    .filter(([_, v]) => isObject(v) || is$(v))
                    .map(([k, v]) => `${expr(v, this.db)} AS ${Validate.alias(k, this.db)}`);

                const all = [...inc, ...comp];
                this._fields = all.length > 0 ? all.join(', ') : null;
            } else if (Array.isArray(proj)) {
                this._fields = proj.map(f => f.includes('.') ? jsonPath(f, this.db) : Validate.col(f, this.db)).join(', ');
            } else if (typeof proj === 'string') {
                this._fields = proj;
            }
            return this;
        }

        sort(obj) { this._sortObj = obj; this._sort = null; return this; }

        skip(n) {
            // SQLite rejects a bare OFFSET; the documented way to skip without a
            // limit is `LIMIT -1 OFFSET n`. limiter() fills in the LIMIT when
            // the caller set one, so only the no-limit case needs it here.
            this._skip = ` OFFSET ${Validate.int(n, 'skip')}`;
            return this;
        }

        limit(n) {
            this._limit = ` LIMIT ${Validate.int(n, 'limit')}`;
            return this;
        }

        distinct() {
            this._distinct = true;
            return this;
        }

        count() {
            this._fields = 'COUNT(*) AS count';
            this._sort = this._limit = this._skip = '';
            this._distinct = false;
            return this;
        }

        toSQL() {
            const fields = this._fields || '*';
            const distinct = this._distinct ? 'DISTINCT ' : '';
            let sql = `SELECT ${distinct}${fields} FROM ${this.table}`;

            // `for...in` + a flag avoids allocating an array of keys just to
            // test whether the query object has any.
            let hasQuery = false;
            if (this.query) { for (const _ in this.query) { hasQuery = true; break; } }
            if (hasQuery) {
                sql += ` WHERE ${filter(this.query, this.db)}`;
            }

            // ORDER BY is built once and reused: toSQL() is called repeatedly
            // on the same query object (logging, retries) and used to redo this.
            if (this._sortObj && this._sort == null) {
                const clauses = Object.entries(this._sortObj).map(([k, ord]) => {
                    const f = k.includes('.') ? jsonPath(k, this.db) : Validate.col(k, this.db);
                    const asc = ord === 1 || ord === 'asc';
                    if (isPg(this.db)) return `${f} ${asc ? 'ASC NULLS FIRST' : 'DESC NULLS LAST'}`;
                    if (this.db === 'mysql' && this._distinct) return `${f} ${asc ? 'ASC' : 'DESC'}`;
                    const nullsFirst = asc ? `CASE WHEN ${f} IS NULL THEN 0 ELSE 1 END` : `CASE WHEN ${f} IS NULL THEN 1 ELSE 0 END`;
                    return `${nullsFirst}, ${f} ${asc ? 'ASC' : 'DESC'}`;
                }).join(', ');
                this._sort = ` ORDER BY ${clauses}`;
            } else if (this._sort == null) {
                this._sort = '';
            }
            // SQLite and MySQL both reject OFFSET without LIMIT. SQLite spells
            // "no limit" as LIMIT -1; MySQL needs a real row count, and
            // 18446744073709551615 is its documented "all rows" value.
            let limit = this._limit;
            if (!limit && this._skip) {
                if (this.db === 'sqlite') limit = ' LIMIT -1';
                else if (this.db === 'mysql') limit = ' LIMIT 18446744073709551615';
            }
            logQuery(sql + this._sort + limit + this._skip, { table: this.table, db: this.db, query: this.query });
            return (sql + this._sort + limit + this._skip).trim();
        }

        toString() {
            return this.toSQL();
        }
    }

    // COLLECTION API
    const collection = (name, db = 'sqlite') => {
        const table = Validate.col(name, db);

        return {
            find: (query = {}, projection) => new FindQuery(table, query, projection, db),
            findOne: (query = {}, projection) => new FindQuery(table, query, projection, db).limit(1),

            insertOne: (doc, opts = {}) => {
                if (!isObject(doc)) throw new Error('insertOne requires a document object');
                return insertMany(table, [doc], db, opts);
            },
            insertMany: (docs, opts = {}) => insertMany(table, Validate.arr(docs, 'insertMany'), db, opts),

            updateOne: (query, update, opts = {}) => {
                let sql = updateMany(table, query, update, db, opts);
                // Only MySQL accepts UPDATE/DELETE ... LIMIT. Postgres, SQLite
                // and DuckDB all reject it, so the clause is MySQL-only.
                if (db === 'mysql') sql += ' LIMIT 1';
                logQuery(sql, { table, db, query, update, opts });
                return sql;
            },
            updateMany: (query, update, opts = {}) => updateMany(table, query, update, db, opts),

            deleteOne: (query, opts = {}) => {
                let sql = deleteMany(table, query, db, opts);
                if (db === 'mysql') sql += ' LIMIT 1';
                logQuery(sql, { table, db, query, opts });
                return sql;
            },
            deleteMany: (query = {}, opts = {}) => deleteMany(table, query, db, opts),

            countDocuments: (query = {}) => {
                let sql = `SELECT COUNT(*) AS count FROM ${table}`;
                if (query && Object.keys(query).length > 0) {
                    sql += ` WHERE ${filter(query, db)}`;
                }

                logQuery(sql, { table, db, query });
                return sql;
            },

            distinct: (field, query = {}) => {
                const f = field.includes('.') ? jsonPath(field, db) : Validate.col(field, db);
                let sql = `SELECT DISTINCT ${f} FROM ${table}`;
                if (query && Object.keys(query).length > 0) {
                    sql += ` WHERE ${filter(query, db)}`;
                }
                logQuery(sql, { table, db, query });
                return sql;
            },

            aggregate: (pipeline) => aggregate(pipeline)(table, db),
        };
    };

    // EXTEND API
    const extend = {
        filter: (ops) => Object.assign(fOps, ops),
        expression: (ops) => Object.assign(eOps, ops),
        update: (ops) => Object.assign(uOps, ops),
        stage: (ops) => Object.assign(sOps, ops),
    };

    const db = (collectionName, database = 'sqlite') => collection(collectionName, database);


    return {
        filter,
        expression: expr,
        aggregate,
        insertMany,
        updateMany,
        deleteMany,
        collection,
        FindQuery,
        extend,
        db
    };
};

// ============================================
// DEFAULT EXPORTS (Full Version)
// ============================================

const fullBuilder = createQueryBuilder({ filterOps, exprOps, updateOps, stageHandlers });

export const { filter, expression, aggregate, insertMany, updateMany, deleteMany, collection, FindQuery, extend, db } = fullBuilder;
export default collection;

// Re-export utilities for building custom versions
export { escape as escape, jsonPath as jsonPath, Validate as validate };
export { isObject as isObject, is$ as is$ };
 
