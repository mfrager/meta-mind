I recommend making `data` a **single flat dictionary schema that accepts either one operation or an array of operations**. This keeps tool calling simple for 4B–9B models while allowing multiple RDF changes in one invocation.

The key simplification is to use one generic operation format for all mutations.

## **1. Compact&#x20;**`data`**&#x20;schema**

```
{
  "ops": [
    {
      "op": "create",
      "id": "ag:project/new",
      "type": "ag:Project",
      "label": "New Project"
    },
    {
      "op": "add",
      "s": "@C4P",
      "p": "ag:relatedProject",
      "v": "ag:project/new"
    },
    {
      "op": "set",
      "id": "#P2D",
      "v": "Michael"
    },
    {
      "op": "delete",
      "id": "#P3F"
    }
  ]
}
```

`ops` contains one or more operations. A single operation is simply an array with one element.

## **2. Four operations**

| Operation | Purpose                             | Required fields |
| --------- | ----------------------------------- | --------------- |
| `create`  | Create an RDF instance              | `id`, `type`    |
| `add`     | Add an attribute or relationship    | `s`, `p`, `v`   |
| `set`     | Replace an existing attribute value | `id`, `v`       |
| `delete`  | Delete an attribute or instance     | `id`            |

Field definitions:

| Field   | Meaning                                 |
| ------- | --------------------------------------- |
| `op`    | Operation                               |
| `id`    | URI, resource alias, or attribute alias |
| `type`  | RDF class                               |
| `label` | Optional human-readable label           |
| `s`     | Subject                                 |
| `p`     | Predicate                               |
| `v`     | Value                                   |

Use `@ID` for resource aliases and `#ID` for attribute aliases. Full or prefixed URIs are also accepted.

For `add`, the harness interprets `v` as a resource when it resolves to a known URI or alias; otherwise it is a literal. To avoid ambiguity, support an optional `dt` field for explicit literal datatypes, and a `ref` field when a resource reference needs explicit disambiguation.

For example:

```
{
  "op": "add",
  "s": "@U7K",
  "p": "ag:prefersLanguage",
  "v": "ag:language/rust",
  "ref": true
}
```

## **3. Create instances with attributes**

Allow `create` to include an optional flat `attrs` dictionary. This avoids requiring separate calls to create a resource and assign its initial properties.

```
{
  "op": "create",
  "id": "ag:project/semantic-runtime",
  "type": "ag:Project",
  "label": "Semantic Runtime",
  "attrs": {
    "ag:status": "ag:Active",
    "ag:language": "ag:language/rust"
  }
}
```

The harness creates the resource, type, label, and attributes in one transaction.

## **4. Batch behavior**

A batch should execute as one atomic transaction by default.

```
{
  "ops": [
    {
      "op": "create",
      "id": "ag:project/semantic-runtime",
      "type": "ag:Project",
      "label": "Semantic Runtime"
    },
    {
      "op": "add",
      "s": "@U7K",
      "p": "ag:workingOn",
      "v": "ag:project/semantic-runtime",
      "ref": true
    },
    {
      "op": "add",
      "s": "ag:project/semantic-runtime",
      "p": "ag:implementationLanguage",
      "v": "Rust",
      "dt": "xsd:string"
    }
  ]
}
```

The harness should:

1. Resolve all aliases and prefixes.
2. Validate all operations.
3. Check duplicate and conflicting changes.
4. Apply the operations in order within one transaction.
5. Commit only if the batch succeeds.
6. Return identifiers for newly created resources and attributes.

If an operation fails, roll back the batch and identify the failing operation.

## **5. Compact tool result**

Return only what the model needs:

```
{
  "ok": true,
  "rev": 125,
  "created": {
    "ag:project/semantic-runtime": "@N4K"
  },
  "attrs": {
    "ag:project/semantic-runtime/ag:implementationLanguage": "#M7Q"
  }
}
```

For failures:

```
{
  "ok": false,
  "error": "Unknown attribute ID",
  "op": 2
}
```

## **6. Final model-facing tool definition**

This is the version I would expose to the LLM:

Tool: data

Purpose: Create, update, and delete persistent RDF data.

Input:\
{\
"ops": [\
{\
"op": "create | add | set | delete",\
"id": "URI or short ID",\
"type": "RDF class",\
"label": "Resource label",\
"s": "Subject URI or @ID",\
"p": "Predicate URI",\
"v": "Value or resource URI",\
"ref": true,\
"dt": "Literal datatype",\
"attrs": {}\
}\
]\
}

Operations:

- create: Create resource using id and type. Optional label and attrs.
- add: Add triple using s, p, v.
- set: Replace attribute identified by id with v.
- delete: Delete attribute or resource identified by id.

Rules:

- ops may contain one or multiple operations.
- @ID references an existing resource.
- \#ID references an existing attribute.
- Accept full URIs and Turtle-style prefixed URIs.
- Use ref=true to explicitly indicate a resource value.
- Use dt to specify a literal datatype.
- Execute batches atomically and in order.
- Return success, revision, and newly generated IDs.
- Never invent short IDs.
- Reject unknown or expired aliases.
- Do not silently overwrite unrelated RDF attributes.

**One important implementation detail:** Have the harness generate `#ID` aliases for individual RDF attributes when compiling prompt context and return new aliases after mutations. This makes updates and deletions precise, while allowing the LLM to work with very short identifiers instead of constructing SPARQL or full RDF statements.

This gives you one tool, one schema, four operations, and native single-or-batch support.
