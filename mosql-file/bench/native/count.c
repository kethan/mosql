/* C cannot count JSON without a JSON library, and a fair contender must
 * actually parse. This is a readable, correct mini-parser for flat objects
 * with string/number/bool values -- ~130 lines all in, no dependencies. If it
 * looks like real work, that is the point: this is the cost the CLI removes.
 *
 * It is also the fastest contender, and the reason is worth knowing: it never
 * allocates. No document tree, no string copies -- it walks line bytes and
 * compares the field it was asked about, in place. That is the same trick
 * mosql-file uses, done by hand for one field. Zig and Go (below) build a
 * std.json.Value / struct per line instead, and pay for it.
 *
 * Scope, stated plainly: this only answers "count rows where city == X" for a
 * flat, one-object-per-line file. The CLI answers that plus $group, $lookup,
 * --sort, CSV, and error handling, and stays correct when the format shifts. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* return pointer just past the string at p (handles \" and \\), sets *len */
static const char *str_end(const char *p) {           /* p at opening quote */
    const char *q = p + 1;
    while (*q && *q != '"') { if (*q == '\\') q++; q++; }
    return q;
}
static const char *skip_ws(const char *p) { while (*p==' '||*p=='\t'||*p=='\r'||*p=='\n') p++; return p; }
/* skip any JSON value; returns pointer after it */
static const char *skip_val(const char *p) {
    p = skip_ws(p);
    if (*p == '"') return str_end(p) + 1;
    if (*p == '{' || *p == '[') {
        char close = (*p == '{') ? '}' : ']';
        int depth = 0;
        while (*p) {
            if (*p == '"') { p = str_end(p); }
            else if (*p == '{' || *p == '[') depth++;
            else if (*p == '}' || *p == ']') { depth--; if (depth == 0) return p + 1; }
            else if (*p == '\\') p++;
            p++;
        }
        return p;
    }
    while (*p && *p != ',' && *p != '}' && *p != ']' && *p != '\n') p++;  /* number/literal */
    return p;
}
/* find top-level "city" value in one line; returns 1 and fills v if found */
static int get_city(const char *line, const char **v, size_t *vlen) {
    const char *p = skip_ws(line);
    if (*p != '{') return 0;
    p++;
    while (*p) {
        p = skip_ws(p);
        if (*p == '}') return 0;
        if (*p != '"') return 0;
        const char *ke = str_end(p);
        size_t klen = (size_t)(ke - p - 1);
        const char *key = p + 1;
        p = skip_ws(ke + 1);
        if (*p != ':') return 0;
        p = skip_ws(p + 1);
        const char *ve = str_end(p);
        if (klen == 4 && memcmp(key, "city", 4) == 0 && *p == '"') {
            *v = p + 1; *vlen = (size_t)(ve - p - 1);
            return 1;
        }
        p = skip_val(p);
        p = skip_ws(p);
        if (*p == ',') p++;
    }
    return 0;
}
int main(int argc, char **argv) {
    if (argc < 3) { fprintf(stderr, "usage: count <file> <city>\n"); return 2; }
    FILE *f = fopen(argv[1], "rb");
    if (!f) { perror(argv[1]); return 1; }
    const char *want = argv[2]; size_t wlen = strlen(want);
    char *line = NULL; size_t cap = 0; ssize_t n; long hits = 0;
    while ((n = getline(&line, &cap, f)) > 0) {
        const char *v; size_t vlen;
        if (get_city(line, &v, &vlen) && vlen == wlen && memcmp(v, want, wlen) == 0) hits++;
    }
    free(line); fclose(f);
    printf("%ld\n", hits);
    return 0;
}
