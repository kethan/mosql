// Stage and update-operator expectations, run against real databases.
//
// Stages are compared on selected columns rather than whole rows, because a
// stage like $group renames and reduces the projection.
export const STAGE_CASES = [
  {
    label: '$match',
    pipeline: [{ $match: { grp: 'a' } }],
    project: 'id',
    expect: [{ id: 1 }, { id: 2 }],
  },
  {
    label: '$sort + $limit',
    pipeline: [{ $sort: { id: 1 } }, { $limit: 2 }],
    project: 'id',
    expect: [{ id: 1 }, { id: 2 }],
  },
  {
    label: '$skip + $limit',
    pipeline: [{ $sort: { id: 1 } }, { $skip: 2 }, { $limit: 2 }],
    project: 'id',
    expect: [{ id: 3 }, { id: 4 }],
  },
  {
    label: '$count',
    pipeline: [{ $count: 'total' }],
    project: 'total',
    expect: [{ total: 5 }],
  },
  {
    label: '$group count',
    pipeline: [{ $group: { _id: '$grp', c: { $sum: 1 } } }],
    project: '_id, c',
    expect: [{ _id: 'a', c: 2 }, { _id: 'b', c: 2 }, { _id: 'c', c: 1 }],
  },
  {
    label: '$group sum',
    pipeline: [{ $group: { _id: '$grp', total: { $sum: '$n' } } }],
    project: '_id, total',
    expect: [{ _id: 'a', total: 15 }, { _id: 'b', total: 20 }, { _id: 'c', total: 5 }],
  },
  {
    label: '$group avg',
    pipeline: [{ $group: { _id: '$grp', avg: { $avg: '$n' } } }],
    project: '_id, avg',
    expect: [{ _id: 'a', avg: 7.5 }, { _id: 'b', avg: 20 }, { _id: 'c', avg: 5 }],
  },
  {
    label: '$group min/max',
    pipeline: [{ $group: { _id: '$grp', lo: { $min: '$n' }, hi: { $max: '$n' } } }],
    project: '_id, lo, hi',
    expect: [{ _id: 'a', lo: 5, hi: 10 }, { _id: 'b', lo: 20, hi: 20 }, { _id: 'c', lo: 5, hi: 5 }],
  },
  {
    label: '$match then $group',
    pipeline: [{ $match: { grp: { $in: ['a', 'b'] } } }, { $group: { _id: '$grp', c: { $sum: 1 } } }],
    project: '_id, c',
    expect: [{ _id: 'a', c: 2 }, { _id: 'b', c: 2 }],
  },
  {
    label: '$addFields',
    pipeline: [{ $match: { id: 1 } }, { $addFields: { doubled: { $multiply: ['$n', 2] } } }],
    project: 'id, doubled',
    expect: [{ id: 1, doubled: 20 }],
  },
  {
    label: '$project',
    pipeline: [{ $match: { id: 1 } }, { $project: { name: 1 } }],
    project: 'name',
    expect: [{ name: 'Alice' }],
  },
  {
    label: '$group $stdDevPop',
    pipeline: [{ $group: { _id: null, sd: { $stdDevPop: '$n' } } }],
    project: 'sd',
    expect: [{ sd: 6.123724 }],
  },
  {
    label: '$group $stdDevSamp',
    pipeline: [{ $group: { _id: null, sd: { $stdDevSamp: '$n' } } }],
    project: 'sd',
    expect: [{ sd: 7.071068 }],
  },
  {
    label: '$sortByCount',
    pipeline: [{ $sortByCount: '$grp' }],
    project: '_id, count',
    expect: [{ _id: 'a', count: 2 }, { _id: 'b', count: 2 }, { _id: 'c', count: 1 }],
  },
  {
    label: 'pipeline $match+$sort+$limit',
    pipeline: [{ $match: { n: { $gte: 5 } } }, { $sort: { n: -1 } }, { $limit: 2 }],
    project: 'id',
    expect: [{ id: 4 }, { id: 1 }],
  },
];
