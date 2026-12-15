// SPDX-License-Identifier: MIT OR Apache-2.0

import { flushPromises, mount } from "@vue/test-utils";
import { useForm } from "vee-validate";
import { describe, expect, it } from "vitest";
import { defineComponent, h } from "vue";
import { z } from "zod";

import { fieldPath, toTypedSchema } from "./zodTypedSchema";

describe("toTypedSchema", () => {
  const schema = z.object({
    name: z.string().trim().min(1, { error: "Enter a name." }),
    tags: z.array(z.string().min(2, { error: "Too short a tag." })),
  });

  it("returns the schema's output when the values are valid", async () => {
    const result = await toTypedSchema(schema).parse({
      name: "  Work ",
      tags: ["ok"],
    });
    expect(result).toEqual({
      value: { name: "Work", tags: ["ok"] },
      errors: [],
    });
  });

  it("groups the messages by field, with VeeValidate's paths", async () => {
    const result = await toTypedSchema(
      schema.extend({
        name: z
          .string()
          .min(1, { error: "Enter a name." })
          .regex(/^[a-z]*$/, { error: "Only letters." }),
      }),
    ).parse({ name: "", tags: ["a", "ok", "b"] });
    expect(result.value).toBeUndefined();
    expect(result.errors).toEqual([
      { path: "name", errors: ["Enter a name."] },
      { path: "tags[0]", errors: ["Too short a tag."] },
      { path: "tags[2]", errors: ["Too short a tag."] },
    ]);
  });

  it("keeps every message of a field", async () => {
    const result = await toTypedSchema(
      z.object({
        name: z
          .string()
          .min(3, { error: "Too few." })
          .regex(/^[a-z]*$/, { error: "Only letters." }),
      }),
    ).parse({ name: "1" });
    expect(result.errors).toEqual([
      { path: "name", errors: ["Too few.", "Only letters."] },
    ]);
  });

  it("runs asynchronous refinements", async () => {
    const result = await toTypedSchema(
      z.object({
        name: z.string().refine(async (value) => value !== "taken", {
          error: "Already used.",
        }),
      }),
    ).parse({ name: "taken" });
    expect(result.errors).toEqual([
      { path: "name", errors: ["Already used."] },
    ]);
  });

  it("validates a VeeValidate form and hands the output to submit", async () => {
    const submitted: unknown[] = [];
    let form: ReturnType<typeof useForm<{ name: string }>> | undefined;
    mount(
      defineComponent({
        setup() {
          form = useForm({
            validationSchema: toTypedSchema(
              z.object({
                name: z.string().trim().min(1, { error: "Enter a name." }),
              }),
            ),
            initialValues: { name: "  " },
          });
          return () => h("div");
        },
      }),
    );
    const current = form as NonNullable<typeof form>;
    const submit = current.handleSubmit((values) => {
      submitted.push(values);
    });

    await submit();
    await flushPromises();
    expect(current.errors.value).toEqual({ name: "Enter a name." });
    expect(submitted).toEqual([]);

    current.setFieldValue("name", " Work ");
    await submit();
    await flushPromises();
    expect(current.errors.value).toEqual({});
    expect(submitted).toEqual([{ name: "Work" }]);
  });
});

describe("fieldPath", () => {
  it("joins keys with dots and puts indices in brackets", () => {
    expect(fieldPath([])).toBe("");
    expect(fieldPath(["name"])).toBe("name");
    expect(fieldPath(["targets", 2, "pattern"])).toBe("targets[2].pattern");
    expect(fieldPath([0, "a"])).toBe("[0].a");
  });
});
