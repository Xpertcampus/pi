// Plain-data entry points of pi-schema's validator, for recording its Rust port (ADR-014). A scaffold: deleted at
// the lift. `formats: true` stands for the standard format checks, which cannot cross as data.

import { formats as standardFormats } from "../../packages/schema/src/formats/index.ts";
import type { CompileOptions, JsonSchema, ParseResult, ValidationError } from "../../packages/schema/src/types.ts";
import { compile } from "../../packages/schema/src/validator.ts";

/** compile()'s options as data. */
export interface Options {
	readonly draft?: "2020-12" | "7";
	readonly formats?: boolean;
	readonly schemas?: Record<string, unknown>;
	readonly unresolvedRefs?: "throw" | "reject";
	readonly coerce?: boolean;
}

function compileOptions(options: Options | undefined): CompileOptions {
	const { formats, ...rest } = options ?? {};
	return { ...rest, formats: formats === true ? standardFormats : undefined } as CompileOptions;
}

/** `compile(schema, options).check(value)`. */
export function check(schema: unknown, value: unknown, options?: Options): boolean {
	return compile(schema as JsonSchema, compileOptions(options)).check(value);
}

/** `compile(schema, options).errors(value)`. */
export function errors(schema: unknown, value: unknown, options?: Options): ValidationError[] {
	return compile(schema as JsonSchema, compileOptions(options)).errors(value);
}

/** `parse(value)` of a validator compiled with `coerce: true`, else `validate(value)`. */
export function parse(schema: unknown, value: unknown, options?: Options): ParseResult<unknown> {
	const o = compileOptions(options);
	return o.coerce === true
		? compile(schema as JsonSchema, { ...o, coerce: true }).parse(value)
		: compile(schema as JsonSchema, o).validate(value);
}
