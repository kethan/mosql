// MySQL 8 rejects a reserved word used as an output alias: `SELECT n * 2 AS
// double` is a syntax error, while sqlite, pg and duckdb accept it silently.
// A MongoDB field named `double`, `order`, `rank`... is perfectly legal, so the
// builder has to quote it for MySQL only. Found by the real-mongod
// differential, which was the first oracle to run aggregate pipelines against
// MySQL 8 rather than just generate strings.
import { createQueryBuilder, filterOps, exprOps, updateOps, stageHandlers } from '../index.js';
import { runStringTest } from './common.js';

const qb = createQueryBuilder({ filterOps, exprOps, updateOps, stageHandlers });
const agg = (p, db) => qb.aggregate(p)(({ mysql: 'm', sqlite: 's' })[db] || 't', db);

// One field name per pipeline stage that produces an output alias.
const RESERVED = 'double';

runStringTest('mysql $addFields quotes a reserved output name',
  () => agg([{ $addFields: { [RESERVED]: { $multiply: ['$n', 2] } } }], 'mysql'),
  'SELECT *, (n * 2) AS `double` FROM (SELECT * FROM m) AS t1');

runStringTest('mysql $project quotes a reserved output name',
  () => agg([{ $project: { id: 1, [RESERVED]: { $multiply: ['$n', 2] } } }], 'mysql'),
  'SELECT id AS id, (n * 2) AS `double` FROM (SELECT * FROM m) AS t1');

runStringTest('mysql $group quotes a reserved accumulator name',
  () => agg([{ $group: { _id: '$grp', [RESERVED]: { $sum: '$n' } } }], 'mysql'),
  'SELECT grp AS _id, SUM(n) AS `double` FROM (SELECT * FROM m) AS t1 GROUP BY grp');

runStringTest('mysql $count quotes a reserved field name',
  () => agg([{ $match: { id: 1 } }, { $count: RESERVED }], 'mysql'),
  'SELECT COUNT(*) AS `double` FROM (SELECT * FROM m WHERE id = 1) AS t1');

// The same pipelines must stay unquoted everywhere else: backticks are a syntax
// error in pg and sqlite, and quoting unconditionally would break them.
runStringTest('sqlite leaves a reserved output name alone',
  () => agg([{ $addFields: { [RESERVED]: { $multiply: ['$n', 2] } } }], 'sqlite'),
  'SELECT *, (n * 2) AS double FROM (SELECT * FROM s) AS t1');

runStringTest('pg leaves a reserved output name alone',
  () => agg([{ $addFields: { [RESERVED]: { $multiply: ['$n', 2] } } }], 'pg'),
  'SELECT *, (n * 2) AS double FROM (SELECT * FROM t) AS t1');

// A non-reserved alias must not gain quotes in MySQL either.
runStringTest('mysql does not quote an ordinary output name',
  () => agg([{ $addFields: { doubled: { $multiply: ['$n', 2] } } }], 'mysql'),
  'SELECT *, (n * 2) AS doubled FROM (SELECT * FROM m) AS t1');
