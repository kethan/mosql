/** Basic-auth credentials. Prefer a proxy: a browser cannot keep these secret. */
export interface CouchAuth {
  username: string;
  password: string;
}

/** Apache CouchDB over HTTP. */
export interface CouchHTTPTarget {
  url: string;
  db: string;
  auth?: CouchAuth;
  /** Inject a `fetch` (tests, or a polyfill). Defaults to the global. */
  fetch?: typeof fetch;
}

/** A PouchDB-compatible handle (needs the `pouchdb-find` plugin). */
export interface CouchPouchTarget {
  find: (body: unknown) => Promise<any>;
  bulkDocs: (body: unknown) => Promise<any>;
  createIndex?: (body: unknown) => Promise<any>;
  auth?: CouchAuth;
}

export type CouchTarget = CouchHTTPTarget | CouchPouchTarget;

export interface CouchOptions {
  /**
   * Field stamped on every document to mark its collection. Defaults to `col`.
   * CouchDB reserves any top-level name starting with `_`, so `_col` is
   * rejected — pass a different name only for a database that already uses it.
   */
  field?: string;
}

export type CouchDoc = Record<string, any>;

/** Chainable read query. Awaitable, or call `.exec()`. */
export interface CouchFindQuery {
  select(projection: string | string[] | Record<string, 0 | 1 | boolean>): this;
  sort(spec: Record<string, 1 | -1 | 'asc' | 'desc'>): this;
  skip(n: number): this;
  limit(n: number): this;
  distinct(): this;
  count(): this;
  exec(): Promise<any>;
  then<T = any, E = never>(ok?: ((v: any) => T | PromiseLike<T>) | null, err?: ((e: E) => any) | null): Promise<T>;
}

export interface CouchWriteResult {
  matchedCount?: number;
  modifiedCount?: number;
  upsertedCount?: number;
  deletedCount?: number;
}

export interface CouchApi {
  find(query?: CouchDoc, projection?: string | string[] | Record<string, any>): CouchFindQuery;
  findOne(query?: CouchDoc, projection?: string | string[] | Record<string, any>): CouchFindQuery;
  countDocuments(query?: CouchDoc): Promise<number>;
  distinct(field: string, query?: CouchDoc): Promise<any[]>;
  insertOne(doc: CouchDoc): Promise<number>;
  insertMany(docs: CouchDoc[]): Promise<number>;
  updateOne(query: CouchDoc, update: CouchDoc, options?: { upsert?: boolean }): Promise<CouchWriteResult>;
  updateMany(query: CouchDoc, update: CouchDoc, options?: { upsert?: boolean }): Promise<CouchWriteResult>;
  deleteOne(query: CouchDoc, options?: { allowDeleteAll?: boolean }): Promise<CouchWriteResult>;
  deleteMany(query: CouchDoc, options?: { allowDeleteAll?: boolean }): Promise<CouchWriteResult>;
  /** Supports `$match`, `$sort`, `$skip`, `$limit`, `$project`, `$count`. */
  aggregate(pipeline?: CouchDoc[]): () => Promise<any[]>;
}

export declare const couch: (target: CouchTarget, collection: string, options?: CouchOptions) => CouchApi;
