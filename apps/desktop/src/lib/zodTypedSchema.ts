// SPDX-License-Identifier: MIT OR Apache-2.0

/**
 * Lets VeeValidate 4 validate a form with a Zod 4 schema.
 *
 * VeeValidate takes a schema as a `TypedSchema`: an object with a `parse`
 * that returns the parsed values, or the error messages of each field.
 * VeeValidate's own adapter, `@vee-validate/zod`, only supports Zod 3,
 * whose releases have a known advisory (GHSA-mrhx-c7xc-m3w5), so the app
 * uses this small one instead. It does what the forms need: it runs the
 * schema and groups its issues by field. It doesn't describe the schema
 * (`describe`, which marks fields as required) or cast initial values
 * (`cast`); VeeValidate works without both.
 *
 * Messages are shown as the schema gives them, so a schema built for a form
 * gives translated ones: an `error` function that looks its message up in
 * vue-i18n, or `ctx.addIssue` in a refinement.
 */

import type { TypedSchema, TypedSchemaError } from "vee-validate";
import type { z } from "zod";

/**
 * The `TypedSchema` of a Zod schema, for `useForm({ validationSchema })`.
 * A form's submit handler gets the schema's output, such as trimmed text.
 */
export function toTypedSchema<TSchema extends z.ZodType>(
  schema: TSchema,
): TypedSchema<z.input<TSchema>, z.output<TSchema>> {
  return {
    __type: "VVTypedSchema",
    async parse(values) {
      const result = await schema.safeParseAsync(values);
      if (result.success) {
        return { value: result.data, errors: [] };
      }
      return { errors: groupByField(result.error.issues) };
    },
  };
}

/**
 * A field's path as VeeValidate names fields: keys joined with `.`, array
 * indices in brackets (`["targets", 2, "pattern"]` is `targets[2].pattern`).
 * The form itself, the empty path, is `""`.
 */
export function fieldPath(path: readonly PropertyKey[]): string {
  let name = "";
  for (const key of path) {
    if (typeof key === "number") {
      name += `[${String(key)}]`;
    } else {
      const part = String(key);
      name += name === "" ? part : `.${part}`;
    }
  }
  return name;
}

/** The messages of each field, in the order Zod reported them. */
function groupByField(issues: readonly z.core.$ZodIssue[]): TypedSchemaError[] {
  const messages = new Map<string, string[]>();
  for (const issue of issues) {
    const path = fieldPath(issue.path);
    const list = messages.get(path) ?? [];
    list.push(issue.message);
    messages.set(path, list);
  }
  return [...messages].map(([path, errors]) => ({ path, errors }));
}
