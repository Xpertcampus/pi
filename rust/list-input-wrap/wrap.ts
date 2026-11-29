// Plain-data entry points of pi-tui's `SelectList`, `SettingsList` and `Input` components
// (`components/select-list.ts`, `settings-list.ts`, `input.ts`), for recording their Rust port (ADR-015). A scaffold:
// deleted at the lift. Keybindings are the defaults. Theme functions are data: `[before, after]` wraps the text.
// Strings that can hold a lone surrogate (rendered lines, values) go out as a string when well-formed, else as the
// array of their UTF-16 code units.

import { Input } from "../../packages/tui/src/components/input.ts";
import { type SelectItem, SelectList, type SelectListTheme } from "../../packages/tui/src/components/select-list.ts";
import { type SettingItem, SettingsList } from "../../packages/tui/src/components/settings-list.ts";
import { setKittyProtocolActive } from "../../packages/tui/src/keys.ts";
import type { Component, TuiMouseEvent } from "../../packages/tui/src/tui.ts";

/** A theme function as data: `text` becomes `before + text + after`; missing: `text` unchanged. */
export type Wrap = [string, string];

/** A mouse event; the fields left out are 0 or false. */
export interface Mouse {
	readonly type: TuiMouseEvent["type"];
	readonly button: TuiMouseEvent["button"];
	readonly x: number;
	readonly y: number;
	readonly wheelDelta?: number;
}

/** One step: render at a width, a key (`handleInput`), a mouse event, the Kitty protocol flag, or a setter. */
export interface Op {
	readonly render?: number;
	readonly input?: string;
	readonly mouse?: Mouse;
	readonly kitty?: boolean;
	readonly setFilter?: string;
	readonly setSelectedIndex?: number;
	readonly getSelectedItem?: boolean;
	readonly updateValue?: [string, string];
	readonly selectItem?: string;
	readonly setValue?: string;
	readonly getValue?: boolean;
	readonly focused?: boolean;
}

/** `[event, ...payload]` in order: renders, callbacks, mouse results and getter results. */
export type Event = unknown[];

function out(s: string): string | number[] {
	return s.isWellFormed() ? s : Array.from({ length: s.length }, (_, i) => s.charCodeAt(i));
}

const fn = (w: Wrap | undefined) => (text: string) => (w ? w[0] + text + w[1] : text);

function mouse(m: Mouse): TuiMouseEvent {
	return { screenX: 0, screenY: 0, width: 0, height: 0, shift: false, alt: false, ctrl: false, ...m };
}

/** Runs the ops every component shares; false when `op` is not one of them. */
function common(c: Component, op: Op, events: Event[]): boolean {
	if (op.render !== undefined) events.push(["render", c.render(op.render).map(out)]);
	else if (op.input !== undefined) c.handleInput?.(op.input);
	else if (op.mouse !== undefined) events.push(["mouse", c.handleMouse?.(mouse(op.mouse)) ?? null]);
	else if (op.kitty !== undefined) setKittyProtocolActive(op.kitty);
	else return false;
	return true;
}

function run(events: Event[], body: () => void): Event[] {
	try {
		body();
		return events;
	} finally {
		setKittyProtocolActive(false);
	}
}

/** `SelectListTheme` as data. */
export interface SelectTheme {
	readonly selectedPrefix?: Wrap;
	readonly selectedText?: Wrap;
	readonly description?: Wrap;
	readonly scrollInfo?: Wrap;
	readonly noMatch?: Wrap;
}

/**
 * `SelectListLayoutOptions` as data. `truncatePrimary` is a template: `{text}`, `{maxWidth}`, `{columnWidth}`,
 * `{selected}` (0 or 1), `{value}`, and `{ellipsis}` (`text` cut to `maxWidth - 1` code units plus `…` when longer).
 */
export interface SelectLayout {
	readonly minPrimaryColumnWidth?: number;
	readonly maxPrimaryColumnWidth?: number;
	readonly truncatePrimary?: string;
}

function selectTheme(t: SelectTheme | undefined): SelectListTheme {
	return {
		selectedPrefix: fn(t?.selectedPrefix),
		selectedText: fn(t?.selectedText),
		description: fn(t?.description),
		scrollInfo: fn(t?.scrollInfo),
		noMatch: fn(t?.noMatch),
	};
}

/** Runs `ops` on `new SelectList(items, maxVisible, theme, layout)`. Events: `select`, `cancel`, `selectionChange`. */
export function selectList(
	items: SelectItem[],
	maxVisible: number,
	theme: SelectTheme | undefined,
	layout: SelectLayout | undefined,
	ops: Op[],
): Event[] {
	const events: Event[] = [];
	return run(events, () => {
		const template = layout?.truncatePrimary;
		const list = new SelectList(items, maxVisible, selectTheme(theme), {
			minPrimaryColumnWidth: layout?.minPrimaryColumnWidth,
			maxPrimaryColumnWidth: layout?.maxPrimaryColumnWidth,
			truncatePrimary:
				template === undefined
					? undefined
					: ({ text, maxWidth, columnWidth, item, isSelected }) =>
							template
								.replaceAll("{text}", text)
								.replaceAll("{maxWidth}", String(maxWidth))
								.replaceAll("{columnWidth}", String(columnWidth))
								.replaceAll("{selected}", isSelected ? "1" : "0")
								.replaceAll("{value}", item.value)
								.replaceAll(
									"{ellipsis}",
									text.length <= maxWidth ? text : `${text.slice(0, Math.max(0, maxWidth - 1))}…`,
								),
		});
		list.onSelect = (item) => events.push(["select", item]);
		list.onCancel = () => events.push(["cancel"]);
		list.onSelectionChange = (item) => events.push(["selectionChange", item]);
		for (const op of ops) {
			if (common(list, op, events)) continue;
			if (op.setFilter !== undefined) list.setFilter(op.setFilter);
			else if (op.setSelectedIndex !== undefined) list.setSelectedIndex(op.setSelectedIndex);
			else if (op.getSelectedItem) events.push(["selectedItem", list.getSelectedItem()]);
		}
	});
}

/** `SettingsListTheme` as data; `submenu` themes the submenus' select lists. */
export interface SettingsTheme {
	readonly label?: Wrap;
	readonly labelSelected?: Wrap;
	readonly value?: Wrap;
	readonly valueSelected?: Wrap;
	readonly description?: Wrap;
	readonly cursor?: string;
	readonly hint?: Wrap;
	readonly submenu?: SelectTheme;
}

/**
 * A submenu as data: a `SelectList` of `values` (preselecting the current value) whose Enter calls
 * `done(value, { navigateTo })` and whose Escape calls `done(undefined, { navigateTo: cancelNavigateTo })`.
 */
export interface Submenu {
	readonly values: string[];
	readonly maxVisible?: number;
	readonly navigateTo?: string;
	readonly cancelNavigateTo?: string;
}

/** `SettingItem` as data. */
export interface Setting {
	readonly id: string;
	readonly label: string;
	readonly description?: string;
	readonly currentValue: string;
	readonly values?: string[];
	readonly submenu?: Submenu;
}

/** Runs `ops` on `new SettingsList(items, maxVisible, theme, onChange, onCancel, options)`. Events: `change`, `cancel`, `submenu`. */
export function settingsList(
	items: Setting[],
	maxVisible: number,
	theme: SettingsTheme | undefined,
	options: { enableSearch?: boolean } | undefined,
	ops: Op[],
): Event[] {
	const events: Event[] = [];
	return run(events, () => {
		const settings: SettingItem[] = items.map(({ submenu, ...item }) => ({
			...item,
			submenu:
				submenu &&
				((currentValue, done) => {
					events.push(["submenu", item.id, currentValue]);
					const list = new SelectList(
						submenu.values.map((v) => ({ value: v, label: v })),
						submenu.maxVisible ?? 5,
						selectTheme(theme?.submenu),
					);
					const index = submenu.values.indexOf(currentValue);
					if (index !== -1) list.setSelectedIndex(index);
					const nav = (to: string | undefined) => (to === undefined ? undefined : { navigateTo: to });
					list.onSelect = (selected) => done(selected.value, nav(submenu.navigateTo));
					list.onCancel = () => done(undefined, nav(submenu.cancelNavigateTo));
					return list;
				}),
		}));
		const list = new SettingsList(
			settings,
			maxVisible,
			{
				label: (text, selected) => fn(selected ? theme?.labelSelected : theme?.label)(text),
				value: (text, selected) => fn(selected ? theme?.valueSelected : theme?.value)(text),
				description: fn(theme?.description),
				cursor: theme?.cursor ?? "→ ",
				hint: fn(theme?.hint),
			},
			(id, value) => events.push(["change", id, value]),
			() => events.push(["cancel"]),
			options,
		);
		for (const op of ops) {
			if (common(list, op, events)) continue;
			if (op.updateValue !== undefined) list.updateValue(op.updateValue[0], op.updateValue[1]);
			else if (op.selectItem !== undefined) list.selectItem(op.selectItem);
		}
	});
}

/** `InputOptions` as data. */
export interface InputSpec {
	readonly prompt?: string;
	readonly placeholder?: string;
	readonly placeholderStyle?: Wrap;
}

/** Runs `ops` on `new Input(options)`. Events: `submit`, `escape`, and `getValue` results. */
export function input(options: InputSpec | undefined, ops: Op[]): Event[] {
	const events: Event[] = [];
	return run(events, () => {
		const field = new Input({
			prompt: options?.prompt,
			placeholder: options?.placeholder,
			placeholderStyle: options?.placeholderStyle && fn(options.placeholderStyle),
		});
		field.onSubmit = (value) => events.push(["submit", out(value)]);
		field.onEscape = () => events.push(["escape"]);
		for (const op of ops) {
			if (common(field, op, events)) continue;
			if (op.setValue !== undefined) field.setValue(op.setValue);
			else if (op.getValue) events.push(["value", out(field.getValue())]);
			else if (op.focused !== undefined) field.focused = op.focused;
		}
	});
}
