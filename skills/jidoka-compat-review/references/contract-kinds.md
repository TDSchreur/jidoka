# Contract kinds

Per kind: what breaks callers, what does not, and where to look. A change is breaking only when an existing, correct caller fails or behaves differently. Adding something optional is not breaking. A rename that keeps the old name working is not breaking.

## HTTP APIs

Routes, methods, status codes, headers, query and path parameters, request and response bodies.

- Breaking: removing or renaming a route or method; changing a path segment or parameter name; removing or renaming a field; changing a field's type or format (number to string, date format); making a request field or header required; changing a success status code or the error shape callers parse; tightening validation (shorter maximum length, smaller enum).
- Not breaking: a new route; a new optional request field; a new response field (unless clients reject unknown fields); a looser validation rule; a redirect from the old route.
- Where to look: route attributes and decorators (`[HttpGet("orders/{id}")]`, `@GetMapping`, `@app.get`), router setup (`router.get(...)`, `Router::new().route(...)`, `urlpatterns`), route prefixes and constants, controller names used in conventions, OpenAPI or Swagger files (`openapi.yaml`, `swagger.json`), DTOs and their serializer settings (`[JsonPropertyName]`, `#[serde(rename)]`, `@JsonProperty`, naming policies).

## GraphQL, gRPC and protobuf

- Breaking: removing or renaming a type, field, query, mutation, service or RPC; changing a field's type; making an argument non-null; reusing or changing a protobuf field number; changing a package name.
- Not breaking: new optional fields, new types, new RPCs; deprecating without removing.
- Where to look: `*.graphql` and `*.proto` files, code-first schema classes and resolvers, generated code checked into the repository.

## CLI

Commands, subcommands, flags, positional arguments, output meant for scripts, exit codes.

- Breaking: removing or renaming a command or flag; changing a flag's default or meaning; making an optional argument required; changing the format of output that scripts parse (JSON keys, column order, machine-readable lines); changing exit codes.
- Not breaking: a new command or optional flag; changes to human-readable help or messages not meant for parsing; a hidden alias that keeps the old name working.
- Where to look: argument parsers and their attributes (`clap` derives, `argparse`, `click`, `cobra`, `commander`, `System.CommandLine`), hand-written `match` or `switch` on arguments, `--json` output structs, `exit(...)` calls, documented usage in the README.

## Configuration and environment

Config file keys, environment variables, their defaults and accepted values.

- Breaking: removing or renaming a key or variable; changing a default; changing the type or accepted values; making an optional key required; moving a key to another section or file.
- Not breaking: a new optional key with a default that keeps the old behavior; accepting the old name as an alias.
- Where to look: config structs and their serializer attributes, `appsettings*.json`, `.env.example`, environment lookups (`std::env::var`, `os.environ`, `process.env`, `Environment.GetEnvironmentVariable`, `IConfiguration["..."]`), defaults in another file, Helm values, Docker and compose files.

## Files and data formats

On-disk files, exports, caches, documents other programs or older versions read.

- Breaking: renaming or removing a field; changing a field's type or encoding; changing the file name or location; a new version older readers reject without a migration.
- Not breaking: a new optional field that readers ignore; reading both old and new formats.
- Where to look: serialized structs and records, schema version constants, file paths, import and export code.

## Database schema read by other code

- Breaking: dropping or renaming a table, column or view; changing a column type or nullability; changing the meaning of stored values; removing a stored procedure other services call.
- Not breaking: a new nullable column or new table; a new index.
- Where to look: migrations (`migrations/`, EF Core `Migrations/`, Flyway `V*__*.sql`, Alembic `versions/`), ORM entity mappings (`[Table]`, `[Column]`, `@Entity`, `#[diesel(table_name)]`), SQL views. Judge whether other code reads the schema; a table only this service uses is internal.

## Events and messages

Event and message payloads, queue, topic and exchange names, routing keys.

- Breaking: renaming a queue, topic or event type; removing or renaming a payload field; changing a field's type or meaning.
- Not breaking: a new optional payload field; a new event type.
- Where to look: message contract classes, topic and queue name constants, publisher and subscriber setup, AsyncAPI or schema registry files.

## Exported library APIs

Public types, functions, methods, traits, interfaces, modules and packages that other code imports.

- Breaking: removing or renaming a public item; changing a signature (parameters, return type, generic bounds); adding a required trait or interface method; making a public type less visible; changing documented behavior; raising the minimum language or runtime version.
- Not breaking: new public items; a new optional parameter where the language allows it without breaking callers; a deprecated re-export under the old name.
- Where to look: `pub` items in `lib.rs` and re-exports, `export` in `index.ts` and `package.json` `exports`, `__init__.py` and `__all__`, `public` members of a published assembly, Go exported (capitalized) names. Only items a published package exposes count; `pub` inside an application binary is internal.

## Public URLs and documented links

- Breaking: moving or removing a page, a download URL or an anchor others link to, without a redirect.
- Not breaking: a new page; a move with a redirect.
- Where to look: static site routes, docs folder structure, redirect files, URLs in READMEs and install scripts.
