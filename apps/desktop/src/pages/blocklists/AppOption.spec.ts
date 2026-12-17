// SPDX-License-Identifier: MIT OR Apache-2.0

// The Add application dialog's search field and rows, and the Blocklists
// tabs' panels, are styled for WCAG 2.2 AA in ways jsdom can't measure, so
// these tests pin the classes that do it: a visible focus ring (2.4.7), a
// field boundary of 3:1 (1.4.11), and secondary text of 4.5:1 on a
// highlighted row (1.4.3).

import { mount } from "@vue/test-utils";
import { describe, expect, it } from "vitest";
import { defineComponent, h } from "vue";

import {
  Command,
  CommandGroup,
  CommandInput,
  CommandList,
} from "@/components/ui/command";
import { Tabs, TabsContent } from "@/components/ui/tabs";
import { createAppI18n } from "@/i18n";

import AppOption from "./AppOption.vue";

describe("Add application dialog styles", () => {
  it("shows the row's executable in text that keeps 4.5:1 when highlighted", () => {
    const wrapper = mount(
      defineComponent(
        () => () =>
          h(Command, null, () =>
            h(CommandList, null, () =>
              h(CommandGroup, null, () =>
                h(AppOption, {
                  value: "c:\\games\\steam.exe",
                  name: "Steam",
                  exe: "steam.exe",
                  path: "C:\\Games\\steam.exe",
                  ticked: false,
                  already: false,
                }),
              ),
            ),
          ),
      ),
      { global: { plugins: [createAppI18n("en")] } },
    );
    const exe = wrapper.get("[title]");
    expect(exe.classes()).toContain("text-foreground/65");
    expect(exe.classes()).not.toContain("text-muted-foreground");
    wrapper.unmount();
  });

  it("gives the search field a full-strength border and a focus ring", () => {
    const wrapper = mount(
      defineComponent(() => () => h(Command, null, () => h(CommandInput))),
    );
    const group = wrapper.get('[data-slot="input-group"]').classes();
    expect(group).toContain("border-input");
    expect(group).not.toContain("border-input/30");
    expect(group).toContain(
      "has-[[data-slot=command-input]:focus-visible]:ring-3",
    );
    expect(group).toContain(
      "has-[[data-slot=command-input]:focus-visible]:border-ring",
    );
    expect(wrapper.find('[data-slot="command-input"]').exists()).toBe(true);
    wrapper.unmount();
  });
});

describe("Tabs panels", () => {
  it("show a focus ring when they take keyboard focus", () => {
    const wrapper = mount(
      defineComponent(
        () => () =>
          h(Tabs, { defaultValue: "sites" }, () =>
            h(TabsContent, { value: "sites" }, () => "youtube.com"),
          ),
      ),
    );
    const panel = wrapper.get('[role="tabpanel"]').classes();
    expect(panel).toContain("focus-visible:ring-3");
    expect(panel).toContain("focus-visible:ring-ring/50");
    wrapper.unmount();
  });
});
