# Port map: pi

33 of 864 units have a Rust port; no original changed since it was recorded.

## Ports

| Unit | Crate | In Rust | Kept in the original | Cases | Last diff | Original |
| --- | --- | --- | --- | ---: | ---: | --- |
| `packages/codemode/src/declarations.ts` | `rust/declarations-rs` | `renderToolOutputType`, `schemaToType`, `resolveSchemaRef` | `renderDeclarations`, `renderToolSignature`, `renderToolSample` | 763 | 763/763 | unchanged |
| `packages/codemode/src/identifier.ts` | `rust/identifier-rs` | `toCodemodeIdentifier` | - | 261 | 261/261 | unchanged |
| `packages/codemode/src/source.ts` | `rust/source-rs` | `parseCodemodeSource` | `CodemodeSourceError` | 305 | 305/305 | unchanged |
| `packages/coding-agent/src/main.ts` | `rust/main-rs` | `createSessionManager` | `main` | 0 | not run | unchanged |
| `packages/mcp/src/config.ts` | `rust/config-rs` | `isMcpServerOverride` | `validateMcpServerConfig` | 229 | 229/229 | unchanged |
| `packages/mcp/src/input-schema.ts` | `rust/input-schema-rs` | `normalizeMcpInputSchema` | - | 226 | 226/226 | unchanged |
| `packages/mcp/src/naming.ts` | `rust/naming-rs` | `mcpNamespace`, `mcpServerSummary` | `createMcpToolName` | 491 | 491/491 | unchanged |
| `packages/mcp/src/oauth/` | `rust/oauth-rs` | `serverSpecificPath`, `registeredRedirectUrls`, `loopbackSettings`, `selectResource`, `stepUpScope`, `responseFromRedirectUrl`, `parseProtectedResourceMetadata`, `parseAuthorizationServerMetadata`, `parseOAuthTokens`, `parseClientInformation` | `createMcpAuthProvider`, `refreshStoredTokens`, `OAuthCallbackServer`, `createOAuthClientProvider`, `offersClientMetadataDocument`, `timedFetch`, `parseWwwAuthenticate`, `discoverProtectedResourceMetadata`, `buildAuthorizationServerDiscoveryUrls`, `discoverAuthorizationServerMetadata`, `discoverOAuthServerInfo`, `resourceUrlFromServerUrl`, `OAuthError`, `OAuthIssuerMismatchError`, `OAuthInsecureEndpointError`, `OAuthRegistrationError`, `McpOAuthAuthorizationRequiredError`, `McpRefreshLockBusyError`, `startAuthorization`, `registerClient`, `exchangeAuthorizationCode`, `refreshAuthorization`, `authorizeMcp`, `adaptOAuthProvider`, `listenForLoopbackSignIn`, `waitForLoopbackSignIn`, `MemoryOAuthStateStore`, `McpOAuthProvider`, `McpSignInCancelledError`, `startMcpSignIn`, `completeMcpSignIn`, `cancellable`, `isHttpUrl` | 2424 | 2424/2424 | unchanged |
| `packages/mcp/src/protocol/` | `rust/protocol-rs` | `toLlmContent`, `normalizeOwnRequestId`, `isObject`, `isJsonRpcId`, `isJsonRpcRequest`, `isJsonRpcNotification`, `isJsonRpcResponse`, `parseJsonRpcMessage` | `McpError`, `McpConnectionClosedError`, `McpTimeoutError`, `McpAbortError`, `toError` | 830 | 830/830 | unchanged |
| `packages/mcp/src/result-schema.ts` | `rust/result-schema-rs` | `createMcpResultSchema` | - | 230 | 230/230 | unchanged |
| `packages/schema/src/annotations.ts` | `rust/annotations-rs` | `newAnnotations`, `ANNOTATING_TRUE`, `ANNOTATING_FALSE` | `indirectAnnotating`, `ignoreAnnotations`, `withFreshAnnotations`, `scopedAnnotating`, `isolateAnnotations`, `annotateAll`, `annotateObject`, `annotateArray`, `annotateAny`, `annotateIf`, `annotateDependent`, `unevaluatedProperties`, `unevaluatedItems` | 7 | 7/7 | unchanged |
| `packages/schema/src/checks.ts` | `rust/checks-rs` | `ALWAYS`, `NEVER`, `IS_ARRAY`, `IS_OBJECT`, `typeMask`, `codePoints`, `isMultiple`, `uniqueCheck`, `deepEqual` | `isObject`, `leafOf`, `and`, `indirect`, `scopedCheck`, `typeCheck`, `maskedAnyCheck`, `bytesCheck`, `stringCheck`, `numberCheck`, `guardObject`, `guardArray`, `declaredObject`, `openObject`, `propertyNamesCheck`, `propertyCountCheck`, `dependentRequiredCheck`, `dependentSchemasCheck`, `listCheck`, `itemsCheck`, `lengthCheck`, `containsCheck`, `enumCheck`, `constCheck`, `anyCheck`, `oneCheck`, `notCheck`, `ifCheck`, `taggedCheck` | 1665 | 1665/1665 | unchanged |
| `packages/schema/src/formats/typebox/` | `rust/typebox-rs` | `IsDate`, `IsDateTime`, `IsDuration`, `IsEmail`, `IsHostname`, `IsIdnEmail`, `IsIdnHostname`, `IsIPv4`, `IsIPv6`, `IsIri`, `IsIriReference`, `IsJsonPointer`, `IsJsonPointerUriFragment`, `IsRegex`, `IsRelativeJsonPointer`, `IsTime`, `IsUri`, `IsUriReference`, `IsUriTemplate`, `IsUrl`, `IsUuid` | - | 36422 | 36422/36422 | unchanged |
| `packages/schema/src/formats/typebox/idna/` | `rust/idna-rs` | `IsHostname`, `IsIdnHostname` | - | 883 | 883/883 | unchanged |
| `packages/schema/src/formats/typebox/idna/format/` | `rust/format-rs` | `HasBidiChars`, `HasRightToLeftCharacters`, `SatisfiesBidiRule`, `IsAcePrefixed`, `Decode`, `Encode` | - | 2388 | 2388/2388 | unchanged |
| `packages/schema/src/formats/typebox/idna/label/` | `rust/label-rs` | `IsAsciiLabel`, `IsPunyLabel`, `IsUnicodeLabel` | - | 2132 | 2132/2132 | unchanged |
| `packages/schema/src/resolver.ts` | `rust/resolver-rs` | `isSchemaObject`, `resolveUri`, `documentOf` | `Resolver` | 1837 | 1837/1837 | unchanged |
| `packages/telemetry/src/render.ts` | `rust/render-rs` | `renderTrace` | - | 236 | 236/236 | unchanged |
| `packages/tui/src/colors.ts` | `rust/colors-rs` | `indexedColor`, `rgbColor`, `oklchColor`, `okhslColor`, `colorToOkhsl`, `parseColor`, `colorToRgb`, `colorToOklch`, `colorToHex`, `mixColors`, `foregroundAnsi`, `backgroundAnsi`, `styleText`, `styleTextWithAnsi` | - | 3531 | 3531/3531 | unchanged |
| `packages/tui/src/fuzzy.ts` | `rust/fuzzy-rs` | `fuzzyMatch` | `fuzzyFilter` | 412 | 412/412 | unchanged |
| `packages/tui/src/keybindings.ts` | `rust/keybindings-rs` | `KeybindingsManager` | `setKeybindings`, `getKeybindings`, `getSelectPageIndex` | 236 | 236/236 | unchanged |
| `packages/tui/src/keys.ts` | `rust/keys-rs` | `setKittyProtocolActive`, `isKittyProtocolActive`, `isKeyRelease`, `isKeyRepeat`, `matchesKey`, `parseKey`, `decodeKittyPrintable`, `decodePrintableKey` | - | 43812 | 43812/43812 | unchanged |
| `packages/tui/src/latex.ts` | `rust/latex-rs` | `renderLatex` | - | 1276 | 1276/1276 | unchanged |
| `packages/tui/src/oklab.ts` | `rust/oklab-rs` | `oklabToOkhslLightness`, `oklabToLinearSrgb`, `rgbToOklab`, `linearSrgbToRgb`, `okhslToRgb`, `rgbToOkhsl` | - | 2447 | 2447/2447 | unchanged |
| `packages/tui/src/program-resume.ts` | `rust/program-resume-rs` | `formatProgramResume`, `formatProgramResumeClear` | `takeProgramResumeToken` | 475 | 475/475 | unchanged |
| `packages/tui/src/program-status.ts` | `rust/program-status-rs` | `isProgramStatusReply`, `formatProgramStatus` | - | 493 | 493/493 | unchanged |
| `packages/tui/src/terminal-colors.ts` | `rust/terminal-colors-rs` | `parseOscColorResponse`, `parseTerminalColorSchemeReport` | - | 473 | 473/473 | unchanged |
| `packages/tui/src/terminal-image.ts` | `rust/terminal-image-rs` | `isImageLine`, `stripImageSequences`, `encodeKitty`, `deleteKittyImage`, `deleteAllKittyImages`, `deleteAllKittyPlacements`, `encodeITerm2`, `calculateImageCellSize`, `calculateImageRows`, `getPngDimensions`, `getJpegDimensions`, `getGifDimensions`, `getWebpDimensions`, `getImageDimensions`, `hyperlink` | `getCellDimensions`, `setCellDimensions`, `detectCapabilities`, `getCapabilities`, `getTerminalColorMode`, `resetCapabilitiesCache`, `setCapabilityOverrides`, `setCapabilities`, `getImageLineExtent`, `allocateImageId`, `registerKittyImageMetadata`, `getMaxKittyImageRows`, `getKittyImageMetadata`, `getKittyImagePlacementRows`, `getKittyImagePlacement`, `cropKittyImageLine`, `renderImage`, `imageFallback` | 9839 | 9839/9839 | unchanged |
| `packages/tui/src/utils.ts` | `rust/utils-rs` | `visibleWidth`, `stripTerminalSequences`, `replaceControlCharacters`, `getGraphemeCellRange`, `getOsc8LinkAtColumn`, `normalizeTerminalOutput`, `extractAnsiCode`, `getActiveBackgroundAnsi`, `flattenLines`, `wrapTextWithAnsi`, `isWhitespaceChar`, `isPunctuationChar`, `truncateToWidth`, `sliceByColumn`, `sliceWithWidth`, `extractSegments` | `getGraphemeSegmenter`, `getWordSegmenter`, `applyBackgroundToLine` | 19279 | 19279/19279 | unchanged |
| `packages/tui/src/wheel-scroll.ts` | `rust/wheel-scroll-rs` | `WheelScrollAccelerator` | - | 234 | 234/234 | unchanged |
| `rust/editor-helpers-wrap/wrap.ts` | `rust/editor-helpers-rs` | `killRing`, `undoStack`, `findWordBackward`, `findWordForward` | - | 2494 | 2482/2494 | unchanged |
| `rust/schema-validator/check.ts` | `rust/schema-validator-rs` | `check`, `errors`, `parse` | - | 13314 | 13314/13314 | unchanged |
| `rust/stdin-buffer-wrap/wrap.ts` | `rust/stdin-buffer-rs` | `stdinBuffer` | - | 2225 | 2225/2225 | unchanged |

## Whole app

| Glue | Runs |
| --- | --- |
| `rust/app/src/units/main.rs` | Rust, handing some cases to the original |

## Not ported yet

In the order `analyze` suggests.

| Unit | Status | Lines | Exports | Readiness |
| --- | --- | ---: | ---: | ---: |
| `apps/p2/plugins/search/query.ts` | ready | 20 | 1 | 100 |
| `apps/p2/plugins/file-index/rank.ts` | ready | 47 | 3 | 94 |
| `packages/coding-agent/src/bun/` | ready | 31 | 1 | 94 |
| `apps/p3/plugins/terminals/plain.ts` | ready | 21 | 1 | 95 |
| `apps/p2/plugins/models/scope.ts` | ready | 54 | 1 | 91 |
| `apps/p3/plugins/providers/overrides.ts` | ready | 43 | 2 | 100 |
| `apps/p2/plugins/tree/toc.ts` | ready | 109 | 1 | 100 |
| `apps/p2/plugins/voice/speech-text.ts` | ready | 106 | 3 | 78 |
| `apps/p2/plugins/terminals/terminal-input.ts` | ready | 7 | 1 | 100 |
| `apps/p3/plugins/prompt/front-matter.ts` | ready | 18 | 1 | 98 |
| `apps/p3/plugins/terminals/terminal-input.ts` | ready | 7 | 1 | 100 |
| `apps/p2/plugins/projects/place.ts` | ready | 20 | 1 | 100 |
| `packages/tui/src/word-navigation.ts` | caution | 76 | 2 | 86 |
| `apps/p2/plugins/prompt/templates.ts` | ready | 112 | 6 | 84 |
| `apps/p2/plugins/subagents/model-list.ts` | caution | 40 | 2 | 94 |
| `apps/p2/plugins/chat-mode/digest.ts` | ready | 128 | 7 | 94 |
| `apps/p2/plugins/terminals/plain.ts` | ready | 116 | 2 | 95 |
| `packages/coding-agent/src/experimental/` | ready | 75 | 0 | 86 |
| `apps/p2/plugins/models/config-value.ts` | ready | 153 | 5 | 85 |
| `packages/chord/src/small-set.ts` | caution | 86 | 1 | 93 |
| `apps/p2/plugins/workspace/protocol.ts` | ready | 111 | 2 | 81 |
| `apps/p2/src/source-resolver.ts` | ready | 80 | 0 | 85 |
| `packages/coding-agent/src/cli.ts` | ready | 5 | 0 | 98 |
| `packages/evals/src/plan.ts` | ready | 54 | 2 | 98 |
| `apps/p2/plugins/ports/protocol.ts` | ready | 43 | 4 | 94 |
| `apps/p2/plugins/voice/choice.ts` | ready | 36 | 4 | 100 |
| `packages/ai/src/image-models.ts` | ready | 34 | 3 | 100 |
| `apps/p2/plugins/terminals/keys.ts` | ready | 88 | 1 | 92 |
| `apps/p2/plugins/voice/barge-in.ts` | ready | 241 | 3 | 94 |
| `apps/p3/plugins/files/places.ts` | ready | 58 | 6 | 87 |
| `packages/durable/src/search.ts` | ready | 127 | 2 | 88 |
| `packages/durable/src/tool-search/` | ready | 88 | 2 | 96 |
| `apps/p2/plugins/mcp/project.ts` | caution | 69 | 1 | 100 |
| `apps/p2/plugins/status/worker.ts` | caution | 115 | 1 | 92 |
| `apps/p3/plugins/harness/agent-parts.ts` | caution | 194 | 1 | 86 |
| `apps/p3/plugins/terminals/viewer-socket.ts` | caution | 122 | 1 | 94 |
| `apps/p3/plugins/things/removal.ts` | caution | 118 | 1 | 85 |
| `packages/coding-agent/src/rpc-entry.ts` | ready | 10 | 0 | 100 |
| `packages/env/src/list-files.ts` | caution | 83 | 2 | 93 |
| `packages/tui/src/stdin-buffer.ts` | caution | 315 | 1 | 77 |
| `apps/p2/plugins/search/db.ts` | ready | 163 | 1 | 83 |
| `apps/p3/plugins/sessions/holding.ts` | ready | 179 | 1 | 92 |
| `apps/p2/plugins/chat/session-start.ts` | caution | 78 | 1 | 94 |
| `apps/p2/plugins/logs/tui.ts` | caution | 191 | 1 | 91 |
| `apps/p2/plugins/projects/contract.ts` | ready | 99 | 3 | 83 |
| `apps/p3/plugins/files/server.ts` | ready | 110 | 0 | 90 |
| `apps/p3/plugins/files/staging.ts` | ready | 106 | 3 | 97 |
| `apps/p3/plugins/harness/roster.ts` | ready | 181 | 9 | 77 |
| `apps/p3/plugins/terminals/terminal-link.ts` | caution | 96 | 1 | 100 |
| `apps/p3/plugins/things/picker.ts` | ready | 143 | 4 | 82 |
| `packages/durable/src/truncate.ts` | ready | 114 | 3 | 100 |
| `packages/env/src/terminal.ts` | caution | 95 | 2 | 100 |
| `apps/p2/plugins/envs/tui.ts` | ready | 202 | 0 | 100 |
| `apps/p2/plugins/familiar/cold.ts` | ready | 23 | 3 | 100 |
| `apps/p2/plugins/powershell/worker.ts` | caution | 122 | 2 | 91 |
| `apps/p2/plugins/subagents/contract.ts` | ready | 94 | 5 | 80 |
| `apps/p2/plugins/subagents/tui.ts` | ready | 202 | 0 | 99 |
| `apps/p2/plugins/terminals/commands.ts` | ready | 133 | 2 | 85 |
| `apps/p2/plugins/terminals/daemon.ts` | ready | 74 | 3 | 99 |
| `apps/p2/plugins/voice/protocol.ts` | ready | 116 | 2 | 95 |
| `apps/p3/plugins/providers/catalog.ts` | ready | 145 | 5 | 96 |
| `apps/p3/plugins/sessions/sweep.ts` | ready | 28 | 1 | 100 |
| `apps/p3/plugins/things/rules.ts` | ready | 322 | 12 | 72 |
| `packages/ai/src/session-resources.ts` | ready | 21 | 2 | 99 |
| `packages/chord/src/output.ts` | ready | 304 | 6 | 67 |
| `packages/env/src/process.ts` | caution | 87 | 2 | 98 |
| `packages/tui/src/alt-screen-search.ts` | ready | 289 | 4 | 81 |
| `packages/tui/src/layout.ts` | caution | 417 | 5 | 90 |
| `apps/p2/plugins/artifacts/tui.ts` | ready | 194 | 0 | 98 |
| `apps/p2/plugins/chat-mode/tui.ts` | caution | 162 | 1 | 100 |
| `apps/p2/plugins/codemode/nested.ts` | ready | 48 | 3 | 100 |
| `apps/p2/plugins/conversations/contract.ts` | ready | 100 | 0 | 100 |
| `apps/p2/plugins/devices/tui.ts` | ready | 95 | 0 | 100 |
| `apps/p2/plugins/login/contract.ts` | ready | 80 | 0 | 100 |
| `apps/p2/plugins/projects/config.ts` | ready | 44 | 4 | 91 |
| `apps/p2/plugins/prompt/tui.ts` | caution | 88 | 1 | 100 |
| `apps/p2/plugins/radius/server.ts` | ready | 111 | 1 | 100 |
| `apps/p2/plugins/send-file/tui.ts` | ready | 159 | 0 | 100 |
| `apps/p2/plugins/send-file/worker.ts` | ready | 52 | 1 | 100 |
| `apps/p2/plugins/sessions/catalog.ts` | ready | 111 | 3 | 96 |
| `apps/p2/plugins/sessions/tui-projects.ts` | ready | 74 | 4 | 96 |
| `apps/p2/plugins/telemetry/contract.ts` | ready | 82 | 0 | 100 |
| `apps/p2/plugins/terminals/contract.ts` | ready | 112 | 0 | 100 |
| `apps/p3/plugins/environments/ring.ts` | caution | 50 | 1 | 100 |
| `apps/p3/plugins/prompt/store.ts` | ready | 90 | 1 | 99 |
| `apps/p3/plugins/providers/server.ts` | ready | 100 | 0 | 99 |
| `apps/p3/plugins/runner/worker.ts` | ready | 34 | 0 | 100 |
| `apps/p3/src/worker.ts` | caution | 115 | 1 | 94 |
| `packages/ai/src/models.generated.ts` | ready | 310 | 0 | 99 |
| `packages/coding-agent/src/migrations.ts` | ready | 215 | 4 | 90 |
| `packages/evals/docker/` | ready | 203 | 0 | 87 |
| `rust/tui-harness/` | ready | 110 | 0 | 90 |
| `apps/p2/plugins/envs/sandbox-host.ts` | ready | 137 | 8 | 83 |
| `apps/p2/plugins/login/server.ts` | ready | 99 | 1 | 97 |
| `apps/p2/plugins/quiet-tools/tui.ts` | caution | 124 | 1 | 95 |
| `apps/p2/plugins/rollups/contract.ts` | ready | 101 | 0 | 98 |
| `apps/p2/plugins/terminals/protocol.ts` | caution | 143 | 2 | 95 |
| `apps/p3/plugins/prompt/watch.ts` | ready | 69 | 2 | 96 |
| `apps/p3/plugins/providers/builtin-catalogs.ts` | ready | 123 | 2 | 93 |
| `apps/p3/plugins/providers/login-catalogs.ts` | ready | 80 | 1 | 89 |
| `apps/p3/plugins/terminals/server.ts` | ready | 114 | 0 | 94 |
| `packages/coding-agent/scripts/` | ready | 301 | 2 | 87 |
| `apps/p2/plugins/artifacts/contract.ts` | ready | 91 | 0 | 96 |
| `apps/p2/plugins/backup/worker.ts` | caution | 69 | 1 | 98 |
| `apps/p2/plugins/cache-warming/warmer.ts` | caution | 99 | 1 | 91 |
| `apps/p2/plugins/chat-mode/worker.ts` | caution | 195 | 1 | 87 |
| `apps/p2/plugins/chat/outbox.ts` | ready | 116 | 3 | 90 |
| `apps/p2/plugins/envs/store.ts` | caution | 35 | 1 | 96 |
| `apps/p2/plugins/file-index/worker.ts` | ready | 102 | 1 | 96 |
| `apps/p2/plugins/mcp/placement.ts` | ready | 223 | 2 | 85 |
| `apps/p2/plugins/ports/contract.ts` | ready | 75 | 0 | 98 |
| `apps/p2/plugins/ports/store.ts` | caution | 151 | 1 | 83 |
| `apps/p2/plugins/rollups/runner.ts` | ready | 140 | 5 | 87 |
| `apps/p2/plugins/workspace/contract.ts` | ready | 90 | 1 | 96 |
| `apps/p3/plugins/backup/contract.ts` | ready | 65 | 0 | 100 |
| `apps/p3/plugins/backup/store.ts` | ready | 174 | 1 | 96 |
| `apps/p3/plugins/canvas/pointers.ts` | ready | 62 | 3 | 95 |
| `apps/p3/plugins/canvas/server.ts` | ready | 67 | 0 | 100 |
| `apps/p3/plugins/canvas/store.ts` | ready | 148 | 1 | 88 |
| `apps/p3/plugins/checklist/store.ts` | ready | 98 | 1 | 97 |
| `apps/p3/plugins/environments/terminal-host.ts` | ready | 323 | 2 | 77 |
| `apps/p3/plugins/harness/model-list.ts` | ready | 105 | 5 | 85 |
| `apps/p3/plugins/notes/server.ts` | ready | 95 | 0 | 93 |
| `apps/p3/plugins/sign-in/invite.ts` | ready | 82 | 1 | 95 |
| `apps/p3/plugins/things/cleanup.ts` | caution | 185 | 2 | 79 |
| `apps/p3/plugins/things/reader.ts` | caution | 124 | 4 | 81 |
| `packages/ai/src/env-api-keys.ts` | blocked | 145 | 0 | 96 |
| `packages/ai/src/telemetry.ts` | caution | 202 | 1 | 96 |
| `packages/chord/src/react/` | keep | 140 | 0 | 95 |
| `packages/tui/src/native-platform.ts` | caution | 49 | 2 | 96 |
| `apps/p2/docs/p3-reviews/session-sync-prototype/` | ready | 175 | 4 | 72 |
| `apps/p2/plugins/drafts/worker.ts` | ready | 53 | 0 | 100 |
| `apps/p2/plugins/mcp/contract.ts` | ready | 124 | 1 | 95 |
| `apps/p2/plugins/ports/tui.ts` | ready | 175 | 0 | 92 |
| `apps/p2/plugins/prompt/context-files.ts` | ready | 172 | 2 | 82 |
| `apps/p2/plugins/search/tui.ts` | ready | 59 | 0 | 100 |
| `apps/p2/plugins/status/server.ts` | ready | 133 | 0 | 95 |
| `apps/p2/plugins/voice/interruption.ts` | ready | 135 | 3 | 95 |
| `apps/p3/plugins/canvas/kind.ts` | ready | 87 | 1 | 94 |
| `apps/p3/plugins/environments/worker.ts` | ready | 54 | 0 | 100 |
| `apps/p3/plugins/notes/store.ts` | ready | 133 | 1 | 94 |
| `apps/p3/plugins/prompt/folder.ts` | ready | 96 | 4 | 90 |
| `apps/p3/plugins/providers/contract.ts` | ready | 122 | 2 | 84 |
| `apps/p3/plugins/sessions/contract.ts` | ready | 80 | 0 | 93 |
| `apps/p3/plugins/sessions/defaults.ts` | ready | 175 | 2 | 91 |
| `apps/p3/plugins/things/lifecycle.ts` | caution | 108 | 1 | 86 |
| `packages/codemode/src/index.ts` | ready | 66 | 0 | 98 |
| `packages/coding-agent/src/index.ts` | ready | 483 | 0 | 93 |
| `packages/durable/test-workers/` | caution | 125 | 1 | 94 |
| `packages/tui/native/win32/` | ready | 205 | 0 | 97 |
| `apps/p2/plugins/agent/tool.ts` | caution | 155 | 1 | 82 |
| `apps/p2/plugins/artifacts/frame.ts` | ready | 10 | 1 | 90 |
| `apps/p2/plugins/chat/draft-history.ts` | ready | 49 | 1 | 100 |
| `apps/p2/plugins/codemode/worker.ts` | ready | 48 | 0 | 100 |
| `apps/p2/plugins/dev-tools/tool.ts` | caution | 60 | 1 | 98 |
| `apps/p2/plugins/discord/contract.ts` | ready | 149 | 0 | 93 |
| `apps/p2/plugins/envs/contract.ts` | ready | 116 | 1 | 92 |
| `apps/p2/plugins/mcp/leases.ts` | ready | 49 | 3 | 100 |
| `apps/p2/plugins/models/tui.ts` | caution | 385 | 1 | 86 |
| `apps/p2/plugins/search/contract.ts` | ready | 112 | 0 | 92 |
| `apps/p2/plugins/sessions/tui-location.ts` | ready | 215 | 6 | 75 |
| `apps/p2/plugins/sharing/tui.ts` | ready | 274 | 0 | 91 |
| `apps/p2/plugins/terminals/detached.ts` | ready | 145 | 5 | 80 |
| `apps/p2/plugins/voice/transcripts.ts` | ready | 178 | 3 | 84 |
| `apps/p3/plugins/control/server.ts` | ready | 48 | 0 | 100 |
| `apps/p3/plugins/environments/store.ts` | ready | 48 | 1 | 100 |
| `apps/p3/plugins/files/kind.ts` | ready | 45 | 0 | 100 |
| `apps/p3/plugins/prompt/server.ts` | ready | 50 | 0 | 100 |
| `apps/p3/plugins/prompt/set.ts` | ready | 58 | 1 | 97 |
| `apps/p3/plugins/providers/contract.server.ts` | ready | 103 | 0 | 92 |
| `apps/p3/plugins/providers/worker.ts` | ready | 144 | 0 | 90 |
| `apps/p3/plugins/sessions/kind.ts` | ready | 47 | 0 | 100 |
| `apps/p3/plugins/things/web.tsx` | keep | 58 | 0 | 98 |
| `apps/p3/src/install.ts` | ready | 51 | 2 | 100 |
| `packages/coding-agent/src/extensions/tool-search/` | ready | 254 | 5 | 76 |
| `packages/coding-agent/src/modes/` | ready | 208 | 3 | 82 |
| `packages/durable/src/documents.ts` | ready | 175 | 9 | 92 |
| `packages/durable/src/timers.ts` | ready | 56 | 2 | 98 |
| `packages/mcp/src/index.ts` | ready | 98 | 0 | 93 |
| `packages/schema/src/coerce.ts` | ready | 472 | 1 | 77 |
| `apps/p2/plugins/backup/contract.ts` | ready | 96 | 2 | 91 |
| `apps/p2/plugins/backup/target.ts` | ready | 77 | 3 | 91 |
| `apps/p2/plugins/backup/uploads.ts` | caution | 134 | 2 | 85 |
| `apps/p2/plugins/chat-mode/contract.ts` | ready | 85 | 6 | 91 |
| `apps/p2/plugins/envs/config.ts` | ready | 130 | 9 | 69 |
| `apps/p2/plugins/envs/remote-env.ts` | caution | 102 | 4 | 90 |
| `apps/p2/plugins/mcp/config.ts` | ready | 139 | 5 | 84 |
| `apps/p2/plugins/models/config.ts` | ready | 40 | 3 | 100 |
| `apps/p2/plugins/models/contract.ts` | ready | 66 | 0 | 93 |
| `apps/p2/plugins/prompt/environment.ts` | caution | 107 | 2 | 90 |
| `apps/p2/plugins/radius/relay-access.ts` | ready | 41 | 2 | 100 |
| `apps/p2/plugins/sharing/contract.ts` | ready | 113 | 0 | 90 |
| `apps/p2/plugins/status/contract.ts` | ready | 65 | 0 | 93 |
| `apps/p2/plugins/terminals/server.ts` | ready | 183 | 0 | 90 |
| `apps/p2/plugins/voice/contract.ts` | ready | 38 | 0 | 100 |
| `apps/p2/plugins/voice/worker.ts` | ready | 150 | 2 | 90 |
| `apps/p2/plugins/workspace/tui.ts` | ready | 352 | 2 | 79 |
| `apps/p2/src/api/v1/` | ready | 234 | 0 | 89 |
| `apps/p3/plugins/backup/server.ts` | ready | 41 | 0 | 100 |
| `apps/p3/plugins/canvas/messages.ts` | ready | 37 | 0 | 100 |
| `apps/p3/plugins/environments/server.ts` | ready | 43 | 0 | 100 |
| `apps/p3/plugins/harness/reporter.ts` | ready | 233 | 2 | 85 |
| `apps/p3/plugins/layout/tree.ts` | ready | 204 | 13 | 83 |
| `apps/p3/plugins/notes/kind.ts` | ready | 36 | 0 | 100 |
| `apps/p3/plugins/providers/logins.ts` | ready | 43 | 4 | 98 |
| `apps/p3/plugins/runner/local-runner.ts` | caution | 176 | 1 | 85 |
| `apps/p3/plugins/sign-in/contract.ts` | ready | 39 | 0 | 100 |
| `apps/p3/plugins/terminals/kind.ts` | ready | 57 | 0 | 95 |
| `apps/p3/plugins/things/contract.ts` | ready | 182 | 10 | 81 |
| `apps/p3/plugins/things/workspace.ts` | ready | 164 | 0 | 91 |
| `apps/p3/src/app.ts` | ready | 36 | 2 | 100 |
| `packages/ai/src/images-api-registry.ts` | caution | 45 | 2 | 100 |
| `packages/schema/src/formats/` | ready | 45 | 0 | 99 |
| `packages/tui/src/index.ts` | ready | 187 | 0 | 90 |
| `apps/p2/plugins/drafts/contract.ts` | ready | 34 | 1 | 100 |
| `apps/p2/plugins/envs/schema.ts` | ready | 38 | 1 | 99 |
| `apps/p2/plugins/envs/secrets.ts` | ready | 116 | 6 | 82 |
| `apps/p2/plugins/locations/contract.ts` | ready | 35 | 0 | 100 |
| `apps/p2/plugins/tree/contract.ts` | ready | 37 | 0 | 99 |
| `apps/p2/plugins/views/contract.ts` | ready | 132 | 1 | 88 |
| `apps/p3/plugins/files/messages.ts` | ready | 34 | 0 | 100 |
| `apps/p3/plugins/notes/messages.ts` | ready | 29 | 0 | 100 |
| `apps/p3/plugins/sign-in/link.ts` | ready | 38 | 4 | 98 |
| `apps/p3/plugins/terminals/answering.ts` | caution | 33 | 1 | 100 |
| `apps/p3/plugins/things/kind-server.ts` | caution | 35 | 2 | 100 |
| `apps/p3/plugins/things/server.ts` | ready | 35 | 0 | 100 |
| `apps/p3/src/files.ts` | ready | 120 | 12 | 85 |
| `packages/ai/src/cli.ts` | ready | 115 | 0 | 83 |
| `packages/durable/src/index.ts` | ready | 250 | 0 | 89 |
| `packages/mcp/src/output-limit.ts` | caution | 47 | 1 | 93 |
| `rust/` | ready | 208 | 0 | 78 |
| `apps/p2/plugins/familiar/contract.ts` | ready | 20 | 0 | 100 |
| `apps/p2/plugins/file-index/listing.ts` | caution | 23 | 1 | 100 |
| `apps/p2/plugins/files/contract.ts` | ready | 46 | 0 | 94 |
| `apps/p2/plugins/locations/tool.ts` | ready | 209 | 2 | 85 |
| `apps/p2/plugins/login/tui.ts` | caution | 447 | 1 | 84 |
| `apps/p2/plugins/mcp/environments.ts` | caution | 30 | 1 | 99 |
| `apps/p2/plugins/prompt/contract.ts` | ready | 23 | 0 | 100 |
| `apps/p2/plugins/send-file/contract.ts` | ready | 22 | 1 | 100 |
| `apps/p2/plugins/subagents/children.ts` | ready | 25 | 0 | 100 |
| `apps/p2/plugins/tree/entry-in-view.ts` | keep | 56 | 0 | 94 |
| `apps/p2/plugins/views/layout.ts` | ready | 327 | 14 | 77 |
| `apps/p2/plugins/workspace/worker.ts` | ready | 259 | 0 | 85 |
| `apps/p3/plugins/checklist/kind.ts` | ready | 22 | 0 | 100 |
| `apps/p3/plugins/checklist/messages.ts` | ready | 20 | 0 | 100 |
| `apps/p3/plugins/checklist/server.ts` | ready | 24 | 0 | 100 |
| `apps/p3/plugins/prompt/confined.ts` | ready | 23 | 1 | 100 |
| `apps/p3/plugins/prompt/skills-kind.ts` | ready | 22 | 0 | 100 |
| `apps/p3/plugins/prompt/worker.ts` | ready | 90 | 0 | 93 |
| `apps/p3/plugins/sessions/contract.server.ts` | ready | 20 | 0 | 100 |
| `apps/p3/plugins/sessions/messages.ts` | ready | 22 | 0 | 100 |
| `apps/p3/plugins/sign-in/sign-ins.ts` | ready | 266 | 1 | 71 |
| `apps/p3/plugins/terminals/messages.ts` | ready | 26 | 0 | 100 |
| `packages/agent/src/proxy.ts` | caution | 320 | 1 | 82 |
| `packages/ai/src/index.ts` | ready | 45 | 0 | 94 |
| `packages/ai/src/legacy-api-aliases.ts` | ready | 83 | 0 | 100 |
| `packages/chord/src/json.ts` | ready | 121 | 2 | 74 |
| `packages/tui/src/native-module-path.ts` | caution | 25 | 1 | 100 |
| `packages/tui/src/tui-main-screen.ts` | caution | 535 | 1 | 67 |
| `apps/p2/plugins/chat/contract.ts` | ready | 221 | 2 | 78 |
| `apps/p2/plugins/devices/contract.ts` | ready | 15 | 0 | 100 |
| `apps/p2/plugins/envs/sandbox-schema.ts` | ready | 18 | 0 | 100 |
| `apps/p2/plugins/logs/contract.ts` | ready | 17 | 0 | 100 |
| `apps/p2/plugins/mcp/windows-command.ts` | ready | 18 | 1 | 100 |
| `apps/p2/plugins/prompt/composer.ts` | ready | 14 | 0 | 100 |
| `apps/p2/plugins/sessions/contract.ts` | ready | 320 | 0 | 84 |
| `apps/p2/plugins/settings/contract.ts` | ready | 16 | 0 | 100 |
| `apps/p2/plugins/status/tui.ts` | caution | 305 | 2 | 75 |
| `apps/p2/plugins/subagents/worker.ts` | ready | 304 | 1 | 75 |
| `apps/p2/plugins/voice/policy.ts` | ready | 12 | 2 | 100 |
| `apps/p3/plugins/canvas/motion.ts` | ready | 19 | 1 | 100 |
| `apps/p3/plugins/environments/contract.terminal-host.server.ts` | ready | 46 | 0 | 93 |
| `apps/p3/plugins/environments/kind.ts` | ready | 17 | 0 | 100 |
| `apps/p3/plugins/environments/messages.ts` | ready | 22 | 0 | 99 |
| `apps/p3/plugins/layout/pane-chips.tsx` | keep | 111 | 0 | 89 |
| `apps/p3/plugins/prompt/instructions-kind.ts` | ready | 19 | 0 | 100 |
| `apps/p3/plugins/providers/kind.ts` | ready | 30 | 0 | 97 |
| `apps/p3/plugins/providers/login-account.ts` | ready | 34 | 2 | 98 |
| `apps/p3/plugins/providers/model-settings-kind.ts` | ready | 19 | 0 | 100 |
| `apps/p3/plugins/runner/server.ts` | ready | 14 | 0 | 100 |
| `apps/p3/plugins/sessions/agent-things.ts` | ready | 16 | 1 | 100 |
| `apps/p3/plugins/sessions/server.ts` | ready | 15 | 0 | 100 |
| `apps/p3/plugins/sessions/worker.ts` | ready | 16 | 0 | 100 |
| `apps/p3/plugins/terminals/ghostty-rows.ts` | ready | 130 | 2 | 90 |
| `apps/p3/plugins/things/tables.ts` | ready | 103 | 0 | 98 |
| `apps/p3/plugins/things/workspaces.ts` | ready | 12 | 1 | 100 |
| `apps/p3/plugins/tools/kind.ts` | ready | 15 | 0 | 100 |
| `apps/p3/plugins/tools/worker.ts` | ready | 13 | 0 | 100 |
| `apps/p3/src/supervisor.ts` | ready | 84 | 0 | 84 |
| `packages/ai/catalog/` | ready | 536 | 8 | 62 |
| `packages/ai/scripts/` | ready | 399 | 8 | 68 |
| `packages/ai/src/cache-warming.ts` | ready | 77 | 5 | 100 |
| `packages/ai/src/images.ts` | caution | 18 | 1 | 100 |
| `packages/ai/src/models-store.ts` | caution | 31 | 1 | 96 |
| `packages/chord/src/index.ts` | ready | 40 | 0 | 94 |
| `apps/p2/plugins/backup/radius-remote.ts` | caution | 211 | 3 | 82 |
| `apps/p2/plugins/backup/uploader.ts` | ready | 187 | 5 | 76 |
| `apps/p2/plugins/envs/connection-revision.ts` | ready | 7 | 1 | 100 |
| `apps/p2/plugins/models/models.ts` | caution | 6 | 1 | 100 |
| `apps/p2/plugins/powershell/contract.ts` | ready | 9 | 0 | 100 |
| `apps/p2/plugins/radius/contract.ts` | ready | 9 | 0 | 100 |
| `apps/p2/plugins/sharing/server.ts` | ready | 453 | 1 | 77 |
| `apps/p2/plugins/subagents/contract.worker.ts` | caution | 169 | 6 | 81 |
| `apps/p2/public/` | ready | 78 | 0 | 82 |
| `apps/p2/src/tui/tools/` | ready | 265 | 15 | 77 |
| `apps/p3/plugins/backup/messages.ts` | ready | 6 | 0 | 100 |
| `apps/p3/plugins/chrome/top-bar.tsx` | keep | 94 | 0 | 96 |
| `apps/p3/plugins/harness/kind.ts` | ready | 9 | 0 | 100 |
| `apps/p3/plugins/harness/subagents.ts` | ready | 295 | 1 | 78 |
| `apps/p3/plugins/prompt/messages.ts` | ready | 10 | 0 | 100 |
| `apps/p3/plugins/sign-in/server.ts` | ready | 9 | 0 | 100 |
| `apps/p3/plugins/terminals/screen.ts` | ready | 16 | 0 | 99 |
| `apps/p3/plugins/things/contract.server.ts` | ready | 278 | 3 | 81 |
| `apps/p3/plugins/things/contract.worker.ts` | caution | 60 | 1 | 86 |
| `apps/p3/plugins/things/group.ts` | ready | 122 | 1 | 94 |
| `apps/p3/plugins/things/serve.ts` | caution | 53 | 1 | 89 |
| `apps/p3/plugins/things/target-view.tsx` | keep | 115 | 0 | 96 |
| `apps/p3/plugins/things/worker.ts` | ready | 8 | 0 | 100 |
| `apps/p3/plugins/tools/messages.ts` | ready | 10 | 0 | 100 |
| `apps/p3/plugins/tools/server.ts` | ready | 6 | 0 | 100 |
| `apps/p3/plugins/transcript/earlier.ts` | keep | 70 | 0 | 94 |
| `apps/p3/src/server.ts` | ready | 425 | 6 | 70 |
| `packages/agent/src/types.ts` | ready | 165 | 0 | 83 |
| `packages/ai/src/compat.ts` | ready | 247 | 11 | 77 |
| `packages/ai/src/oauth.ts` | ready | 9 | 0 | 100 |
| `packages/chord/src/lists.ts` | caution | 8 | 1 | 100 |
| `packages/chord/src/node/` | ready | 28 | 1 | 95 |
| `packages/env/src/index.ts` | ready | 33 | 0 | 94 |
| `packages/schema/src/index.ts` | ready | 33 | 0 | 94 |
| `packages/schema/src/typebox-static.ts` | ready | 71 | 0 | 99 |
| `vitest.base.ts` | ready | 94 | 0 | 98 |
| `apps/p2/plugins/history/tools.ts` | ready | 366 | 4 | 71 |
| `apps/p2/plugins/mcp/instances.ts` | caution | 328 | 1 | 73 |
| `apps/p2/plugins/proxy-marker/contract.ts` | ready | 3 | 0 | 100 |
| `apps/p2/plugins/terminals/tool.ts` | caution | 290 | 1 | 79 |
| `apps/p3/plugins/chrome/corner-menu.tsx` | keep | 72 | 0 | 97 |
| `apps/p3/plugins/environments/contract.server.ts` | ready | 92 | 3 | 80 |
| `apps/p3/plugins/environments/contract.ts` | ready | 20 | 0 | 95 |
| `apps/p3/plugins/providers/session-models.ts` | ready | 254 | 1 | 82 |
| `apps/p3/plugins/sessions/new-session.tsx` | keep | 86 | 0 | 94 |
| `apps/p3/plugins/terminals/worker.ts` | ready | 82 | 0 | 90 |
| `apps/p3/plugins/things/admission.ts` | ready | 79 | 4 | 80 |
| `apps/p3/plugins/things/kind.ts` | caution | 353 | 4 | 70 |
| `apps/p3/plugins/transcript/entries.tsx` | keep | 167 | 0 | 92 |
| `apps/p3/plugins/transcript/session-view.tsx` | keep | 131 | 0 | 92 |
| `apps/p3/plugins/transcript/transcript-pane.tsx` | keep | 101 | 0 | 96 |
| `apps/p3/scripts/` | ready | 364 | 10 | 65 |
| `packages/durable/src/errors.ts` | caution | 49 | 7 | 89 |
| `packages/durable/src/ids.ts` | ready | 7 | 2 | 98 |
| `packages/evals/src/cli.ts` | ready | 174 | 0 | 73 |
| `packages/evals/src/docker.ts` | ready | 162 | 5 | 91 |
| `packages/mcp/src/testing/` | ready | 1 | 0 | 100 |
| `packages/schema/src/builders.ts` | ready | 149 | 20 | 92 |
| `packages/schema/src/compiler.ts` | caution | 551 | 1 | 68 |
| `packages/telemetry/src/testing/` | caution | 381 | 1 | 75 |
| `apps/p2/plugins/scope-prompt/scopes.ts` | ready | 92 | 2 | 86 |
| `apps/p2/plugins/terminals/service.ts` | caution | 366 | 3 | 70 |
| `apps/p3/plugins/canvas/board-view.tsx` | keep | 229 | 0 | 93 |
| `apps/p3/plugins/canvas/worker.ts` | ready | 82 | 0 | 94 |
| `apps/p3/plugins/checklist/worker.ts` | ready | 96 | 0 | 93 |
| `apps/p3/plugins/environments/machines.ts` | ready | 133 | 1 | 88 |
| `apps/p3/plugins/terminals/socket.ts` | ready | 114 | 1 | 90 |
| `apps/p3/plugins/terminals/terminals-view.tsx` | keep | 106 | 0 | 86 |
| `apps/p3/plugins/things/who-is-here.tsx` | keep | 104 | 0 | 94 |
| `apps/p3/plugins/transcript/composer.tsx` | keep | 86 | 0 | 88 |
| `packages/ai/catalog/sources/` | ready | 525 | 12 | 70 |
| `packages/ai/src/model-catalog.ts` | caution | 69 | 3 | 97 |
| `packages/chord/src/context/` | ready | 133 | 10 | 74 |
| `packages/schema/src/shared.ts` | ready | 20 | 2 | 92 |
| `packages/telemetry/src/metrics.ts` | caution | 119 | 1 | 86 |
| `apps/p2/plugins/chat/worker.ts` | ready | 534 | 0 | 66 |
| `apps/p2/plugins/devices/owner-access.ts` | ready | 164 | 2 | 72 |
| `apps/p2/plugins/mcp/tools.ts` | ready | 331 | 3 | 66 |
| `apps/p2/plugins/sharing/store.ts` | ready | 341 | 6 | 66 |
| `apps/p3/plugins/canvas/toolbar.tsx` | keep | 102 | 0 | 92 |
| `apps/p3/plugins/chrome/frame.tsx` | keep | 195 | 0 | 90 |
| `apps/p3/plugins/layout/pane-layout.tsx` | keep | 32 | 0 | 91 |
| `apps/p3/plugins/notes/worker.ts` | ready | 114 | 0 | 92 |
| `apps/p3/plugins/runner/worker-process.ts` | caution | 196 | 1 | 86 |
| `apps/p3/plugins/sessions/waker.ts` | ready | 51 | 1 | 90 |
| `apps/p3/plugins/things/invite-dialog.tsx` | keep | 182 | 0 | 92 |
| `apps/p3/plugins/things/settings-view.tsx` | keep | 212 | 0 | 91 |
| `apps/p3/plugins/things/what-is-here.tsx` | keep | 140 | 0 | 91 |
| `packages/agent/src/index.ts` | ready | 5 | 0 | 95 |
| `packages/chord/src/telemetry-sqlite/` | caution | 387 | 7 | 73 |
| `packages/codemode/src/portable.ts` | ready | 47 | 0 | 100 |
| `packages/durable/src/signals.ts` | caution | 238 | 7 | 83 |
| `packages/schema/src/explain.ts` | ready | 358 | 1 | 73 |
| `packages/telemetry/src/index.ts` | ready | 387 | 2 | 76 |
| `apps/p2/plugins/models/resources.ts` | caution | 272 | 1 | 71 |
| `apps/p3/plugins/chrome/view-boundary.tsx` | keep | 37 | 0 | 99 |
| `apps/p3/plugins/environments/contract.web.tsx` | keep | 39 | 0 | 100 |
| `apps/p3/plugins/layout/pane-splits.tsx` | keep | 272 | 0 | 89 |
| `apps/p3/src/web/` | keep | 63 | 0 | 86 |
| `packages/codemode/src/types.ts` | ready | 110 | 0 | 89 |
| `packages/coding-agent/src/config.ts` | ready | 510 | 35 | 71 |
| `packages/durable/src/images/` | ready | 409 | 7 | 63 |
| `packages/mcp/src/model-content.ts` | caution | 60 | 1 | 88 |
| `apps/p2/plugins/backup/chunked-remote.ts` | caution | 71 | 1 | 83 |
| `apps/p2/plugins/mcp/server.ts` | caution | 412 | 1 | 71 |
| `apps/p3/plugins/checklist/checklist-view.tsx` | keep | 137 | 0 | 86 |
| `apps/p3/plugins/providers/catalog-store.ts` | ready | 52 | 1 | 94 |
| `apps/p3/plugins/sessions/follow.ts` | ready | 31 | 1 | 100 |
| `apps/p3/plugins/sessions/session.ts` | ready | 113 | 2 | 87 |
| `apps/p3/plugins/sign-in/owner.ts` | ready | 55 | 1 | 93 |
| `apps/p3/plugins/things/me.ts` | ready | 28 | 1 | 100 |
| `apps/p3/plugins/things/page-messages.ts` | ready | 105 | 0 | 86 |
| `packages/ai/src/providers/images/` | ready | 50 | 2 | 94 |
| `packages/ai/src/types.ts` | ready | 577 | 0 | 72 |
| `packages/env/src/errors.ts` | caution | 31 | 2 | 99 |
| `packages/env/src/watch.ts` | caution | 137 | 1 | 85 |
| `packages/evals/src/report.ts` | ready | 449 | 4 | 63 |
| `packages/schema/src/validator.ts` | caution | 62 | 3 | 91 |
| `packages/tui/src/kill-ring.ts` | caution | 24 | 1 | 100 |
| `packages/tui/src/terminal.ts` | ready | 442 | 7 | 66 |
| `apps/p2/plugins/artifacts/pages.ts` | caution | 102 | 1 | 79 |
| `apps/p2/src/hosts/web/` | keep | 299 | 0 | 66 |
| `apps/p3/plugins/canvas/web.tsx` | keep | 20 | 0 | 100 |
| `apps/p3/plugins/checklist/web.tsx` | keep | 20 | 0 | 100 |
| `apps/p3/plugins/environments/machine-view.tsx` | keep | 21 | 0 | 100 |
| `apps/p3/plugins/environments/web.tsx` | keep | 20 | 0 | 100 |
| `apps/p3/plugins/files/web.tsx` | keep | 20 | 0 | 100 |
| `apps/p3/plugins/notes/web.tsx` | keep | 20 | 0 | 100 |
| `apps/p3/plugins/providers/model-settings-store.ts` | ready | 30 | 1 | 98 |
| `apps/p3/plugins/sessions/facts.ts` | ready | 18 | 1 | 100 |
| `apps/p3/plugins/terminals/web.tsx` | keep | 20 | 0 | 100 |
| `apps/p3/plugins/things/access.ts` | caution | 562 | 1 | 46 |
| `apps/p3/plugins/things/add-thing.tsx` | keep | 312 | 0 | 82 |
| `apps/p3/plugins/things/answer.ts` | ready | 20 | 1 | 100 |
| `apps/p3/plugins/things/navigator.tsx` | keep | 286 | 0 | 86 |
| `apps/p3/plugins/things/one.ts` | ready | 19 | 1 | 100 |
| `apps/p3/plugins/things/workspace-object.ts` | ready | 220 | 1 | 84 |
| `apps/p3/plugins/transcript/contract.ts` | ready | 22 | 0 | 100 |
| `apps/p3/plugins/transcript/web.tsx` | keep | 17 | 0 | 100 |
| `apps/p3/plugins/transcript/worker.ts` | ready | 197 | 0 | 82 |
| `apps/p3/src/local-socket.ts` | ready | 279 | 7 | 61 |
| `packages/ai/src/bun-oauth.ts` | ready | 23 | 1 | 100 |
| `packages/chord/src/telemetry.ts` | ready | 535 | 11 | 69 |
| `packages/chord/src/watch.ts` | caution | 307 | 2 | 69 |
| `packages/env/src/ssh.ts` | ready | 420 | 13 | 63 |
| `apps/p2/plugins/artifacts/local-item.ts` | keep | 19 | 0 | 91 |
| `apps/p2/plugins/familiar/web.tsx` | keep | 103 | 0 | 97 |
| `apps/p2/plugins/history/tui.ts` | ready | 87 | 0 | 98 |
| `apps/p2/plugins/terminals/new-terminal.ts` | keep | 17 | 0 | 90 |
| `apps/p2/plugins/views/kinds.ts` | ready | 14 | 2 | 86 |
| `apps/p2/plugins/views/pane-kit.tsx` | keep | 41 | 0 | 87 |
| `apps/p3/plugins/backup/worker.ts` | ready | 12 | 0 | 100 |
| `apps/p3/plugins/canvas/drawing.tsx` | keep | 157 | 0 | 84 |
| `apps/p3/plugins/canvas/motion-hooks.tsx` | keep | 29 | 0 | 96 |
| `apps/p3/plugins/chrome/connection.tsx` | keep | 14 | 0 | 100 |
| `apps/p3/plugins/chrome/me-page.tsx` | keep | 24 | 0 | 98 |
| `apps/p3/plugins/environments/this-device.ts` | ready | 225 | 1 | 76 |
| `apps/p3/plugins/harness/contract.worker.ts` | ready | 11 | 0 | 100 |
| `apps/p3/plugins/harness/web.tsx` | keep | 8 | 0 | 100 |
| `apps/p3/plugins/layout/web.tsx` | keep | 9 | 0 | 100 |
| `apps/p3/plugins/notes/notes-view.tsx` | keep | 209 | 0 | 83 |
| `apps/p3/plugins/prompt/web.tsx` | keep | 12 | 0 | 100 |
| `apps/p3/plugins/providers/web.tsx` | keep | 12 | 0 | 100 |
| `apps/p3/plugins/sessions/store.ts` | ready | 276 | 1 | 77 |
| `apps/p3/plugins/sessions/web.tsx` | keep | 13 | 0 | 100 |
| `apps/p3/plugins/things/invites.ts` | caution | 163 | 1 | 69 |
| `apps/p3/plugins/tools/web.tsx` | keep | 8 | 0 | 100 |
| `apps/p3/src/minimum-node.ts` | ready | 10 | 1 | 100 |
| `packages/ai/src/compat/` | ready | 36 | 0 | 94 |
| `packages/chord/src/registries/` | caution | 597 | 7 | 60 |
| `packages/codemode/src/cloudflare.ts` | caution | 27 | 2 | 97 |
| `packages/coding-agent/src/extensions/` | ready | 11 | 0 | 100 |
| `packages/durable/src/entries.ts` | caution | 16 | 1 | 100 |
| `packages/schema/src/formats/typebox/idna/pattern/` | ready | 68 | 0 | 86 |
| `packages/tui/src/native-modifiers.ts` | ready | 11 | 1 | 100 |
| `packages/tui/src/undo-stack.ts` | caution | 15 | 1 | 100 |
| `apps/p2/plugins/discord/relay.ts` | caution | 585 | 6 | 48 |
| `apps/p2/plugins/discord/web.tsx` | keep | 69 | 0 | 98 |
| `apps/p2/plugins/ports/activity.tsx` | keep | 97 | 0 | 95 |
| `apps/p2/plugins/send-file/activity.tsx` | keep | 90 | 0 | 96 |
| `apps/p2/plugins/subagents/activity.tsx` | keep | 84 | 0 | 96 |
| `apps/p2/plugins/terminals/web.tsx` | keep | 119 | 0 | 96 |
| `apps/p2/src/source.ts` | ready | 2 | 0 | 100 |
| `apps/p3/plugins/chrome/messages.ts` | ready | 19 | 0 | 96 |
| `apps/p3/plugins/chrome/web.tsx` | keep | 4 | 0 | 100 |
| `apps/p3/plugins/harness/messages.ts` | ready | 7 | 0 | 100 |
| `apps/p3/plugins/harness/server.ts` | ready | 6 | 0 | 100 |
| `apps/p3/plugins/layout/messages.ts` | ready | 7 | 0 | 99 |
| `apps/p3/plugins/things/lists.ts` | ready | 493 | 2 | 67 |
| `apps/p3/plugins/things/migration.ts` | caution | 7 | 1 | 100 |
| `apps/p3/plugins/things/people.ts` | ready | 232 | 2 | 74 |
| `apps/p3/plugins/things/use-page.ts` | keep | 81 | 0 | 82 |
| `apps/p3/plugins/things/who-may.tsx` | keep | 367 | 0 | 80 |
| `apps/p3/plugins/transcript/messages.ts` | ready | 22 | 0 | 96 |
| `apps/p3/src/bin.ts` | ready | 341 | 0 | 66 |
| `packages/agent/src/stream-fn.ts` | caution | 11 | 2 | 99 |
| `packages/ai/catalog/families/` | ready | 340 | 14 | 79 |
| `packages/ai/src/bedrock-provider.ts` | ready | 5 | 0 | 100 |
| `packages/ai/src/lazy-bedrock-provider.ts` | ready | 4 | 1 | 100 |
| `packages/durable/src/tasks.ts` | caution | 6 | 1 | 100 |
| `packages/tui/src/layout-node.ts` | caution | 42 | 1 | 91 |
| `rust/tui-cases/edit-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/edit.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/paste-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/paste.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/prompt-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/prompt.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/resize-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/resize.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/sigterm-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/sigterm.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/slash-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/slash.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/startup-legacy-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/startup-legacy.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/startup-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/startup-silent-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/startup-silent.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/startup.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/tool-read-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/tool-read.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/unicode-regular.in/src/` | ready | 1 | 0 | 100 |
| `rust/tui-cases/unicode.in/src/` | ready | 1 | 0 | 100 |
| `apps/p2/plugins/artifacts/bridge.ts` | ready | 111 | 0 | 94 |
| `apps/p2/plugins/artifacts/viewer.ts` | ready | 23 | 2 | 92 |
| `apps/p2/plugins/chat-mode/web.tsx` | keep | 145 | 0 | 93 |
| `apps/p2/plugins/codemode/card.ts` | ready | 128 | 0 | 87 |
| `apps/p2/plugins/coding-tools/activity.tsx` | keep | 162 | 0 | 85 |
| `apps/p2/plugins/models/fake.ts` | caution | 240 | 1 | 65 |
| `apps/p2/plugins/settings/commands.tsx` | keep | 93 | 0 | 89 |
| `apps/p2/plugins/telemetry/web.tsx` | keep | 73 | 0 | 90 |
| `apps/p2/plugins/terminals/tui.ts` | ready | 40 | 0 | 95 |
| `apps/p2/plugins/views/panes.tsx` | keep | 182 | 0 | 94 |
| `apps/p3/plugins/harness/activity.ts` | ready | 18 | 2 | 95 |
| `apps/p3/plugins/providers/messages.ts` | ready | 14 | 0 | 96 |
| `packages/chord/src/tui/` | ready | 533 | 7 | 53 |
| `packages/env/src/connection.ts` | ready | 375 | 4 | 55 |
| `packages/evals/src/harness.ts` | ready | 504 | 7 | 50 |
| `packages/tui/src/editor-component.ts` | ready | 16 | 0 | 94 |
| `apps/p2/plugins/artifacts/activity.tsx` | keep | 177 | 0 | 88 |
| `apps/p2/plugins/codemode/activity.tsx` | keep | 58 | 0 | 97 |
| `apps/p2/plugins/devices/web.tsx` | keep | 152 | 0 | 92 |
| `apps/p2/plugins/history/activity.tsx` | keep | 167 | 0 | 89 |
| `apps/p2/plugins/locations/worker.ts` | ready | 91 | 0 | 87 |
| `apps/p2/plugins/search/worker.ts` | ready | 156 | 0 | 82 |
| `apps/p2/plugins/web-shell/commands.tsx` | keep | 102 | 0 | 93 |
| `apps/p2/plugins/web-shell/web.tsx` | keep | 52 | 0 | 99 |
| `apps/p2/plugins/workspace/fuzzy.ts` | ready | 308 | 1 | 73 |
| `apps/p3/plugins/harness/worker.ts` | ready | 286 | 0 | 77 |
| `apps/p3/plugins/layout/contract.web.tsx` | keep | 31 | 0 | 90 |
| `apps/p3/plugins/providers/login-providers.ts` | ready | 20 | 1 | 92 |
| `apps/p3/plugins/providers/store.ts` | ready | 343 | 2 | 73 |
| `apps/p3/plugins/providers/turns.ts` | caution | 12 | 1 | 94 |
| `packages/codemode/src/wasm.ts` | ready | 22 | 1 | 91 |
| `packages/mcp/src/auth-provider.ts` | ready | 11 | 0 | 95 |
| `packages/telemetry/src/noop.ts` | ready | 28 | 0 | 90 |
| `apps/p2/plugins/agent-plugins/skills/writing-p2-plugins/example/counter/web.tsx` | keep | 48 | 0 | 99 |
| `apps/p2/plugins/cache-warming/worker.ts` | ready | 89 | 0 | 89 |
| `apps/p2/plugins/conversations/activity.tsx` | keep | 56 | 0 | 95 |
| `apps/p2/plugins/conversations/web.tsx` | keep | 45 | 0 | 99 |
| `apps/p2/plugins/logs/web.tsx` | keep | 119 | 0 | 87 |
| `apps/p2/plugins/mcp/pages.ts` | ready | 57 | 3 | 95 |
| `apps/p2/plugins/models/model-store.ts` | caution | 88 | 1 | 80 |
| `apps/p2/plugins/ports/PortsPanel.tsx` | keep | 186 | 0 | 90 |
| `apps/p2/plugins/ports/server.ts` | ready | 118 | 0 | 88 |
| `apps/p2/plugins/scope-prompt/mode.ts` | keep | 61 | 0 | 88 |
| `apps/p2/plugins/sessions/BranchSheet.tsx` | keep | 68 | 0 | 92 |
| `apps/p2/plugins/sessions/SessionSheet.tsx` | keep | 77 | 0 | 90 |
| `apps/p2/plugins/subagents/commands.tsx` | keep | 132 | 0 | 88 |
| `apps/p2/plugins/terminals/activity.tsx` | keep | 58 | 0 | 96 |
| `apps/p2/plugins/tree/TreePanel.tsx` | keep | 204 | 0 | 91 |
| `apps/p2/plugins/views/doc.ts` | ready | 188 | 12 | 71 |
| `apps/p2/plugins/workspace/web.tsx` | keep | 131 | 0 | 89 |
| `apps/p3/plugins/files/transfers.ts` | ready | 242 | 1 | 66 |
| `apps/p3/plugins/providers/sign-in.ts` | ready | 366 | 1 | 72 |
| `apps/p3/plugins/things/messages.ts` | ready | 24 | 0 | 90 |
| `packages/ai/src/lazy-oauth.ts` | ready | 14 | 1 | 92 |
| `packages/chord/src/telemetry-ingest/` | ready | 583 | 6 | 54 |
| `apps/p2/plugins/agent/activity.tsx` | keep | 43 | 0 | 97 |
| `apps/p2/plugins/backup/server.ts` | ready | 129 | 0 | 88 |
| `apps/p2/plugins/chat/model-screens.ts` | keep | 45 | 0 | 87 |
| `apps/p2/plugins/chat/tui-commands.ts` | ready | 158 | 3 | 75 |
| `apps/p2/plugins/files/worker.ts` | ready | 103 | 0 | 81 |
| `apps/p2/plugins/logs/server.ts` | ready | 155 | 0 | 81 |
| `apps/p2/plugins/mcp/probe.ts` | caution | 58 | 1 | 80 |
| `apps/p2/plugins/mcp/routes.ts` | ready | 98 | 1 | 84 |
| `apps/p2/plugins/models/server.ts` | ready | 60 | 0 | 93 |
| `apps/p2/plugins/ports/web.tsx` | keep | 37 | 0 | 99 |
| `apps/p2/plugins/projects/store.ts` | ready | 39 | 0 | 98 |
| `apps/p2/plugins/projects/worker.ts` | ready | 66 | 0 | 92 |
| `apps/p2/plugins/subagents/server.ts` | ready | 76 | 0 | 88 |
| `apps/p2/plugins/terminals/commands.tsx` | keep | 45 | 0 | 97 |
| `apps/p2/plugins/tree/web.tsx` | keep | 32 | 0 | 99 |
| `apps/p2/plugins/views/Workbench.tsx` | keep | 358 | 0 | 83 |
| `apps/p2/plugins/views/activity.tsx` | keep | 38 | 0 | 98 |
| `apps/p2/plugins/views/web.tsx` | keep | 38 | 0 | 99 |
| `apps/p2/plugins/workspace/commands.tsx` | keep | 41 | 0 | 97 |
| `apps/p2/plugins/workspace/server.ts` | ready | 174 | 0 | 79 |
| `packages/ai/src/auth/` | blocked | 415 | 0 | 57 |
| `packages/chord/src/sqlite/` | caution | 381 | 5 | 35 |
| `apps/p2/plugins/agent-plugins/skills/writing-p2-plugins/example/counter/server.ts` | ready | 101 | 0 | 87 |
| `apps/p2/plugins/artifacts/commands.tsx` | keep | 147 | 0 | 80 |
| `apps/p2/plugins/chat/server.ts` | ready | 59 | 0 | 91 |
| `apps/p2/plugins/coding-tools/cards.ts` | ready | 226 | 0 | 81 |
| `apps/p2/plugins/envs/SecretsSection.tsx` | keep | 182 | 0 | 86 |
| `apps/p2/plugins/envs/secret-presets.ts` | ready | 36 | 0 | 96 |
| `apps/p2/plugins/familiar/server.ts` | ready | 55 | 0 | 93 |
| `apps/p2/plugins/files/server.ts` | ready | 204 | 0 | 77 |
| `apps/p2/plugins/files/uploads.ts` | ready | 56 | 4 | 85 |
| `apps/p2/plugins/locations/server.ts` | ready | 60 | 0 | 91 |
| `apps/p2/plugins/mcp/tui.ts` | ready | 192 | 0 | 85 |
| `apps/p2/plugins/mcp/web.tsx` | keep | 250 | 0 | 86 |
| `apps/p2/plugins/models/worker.ts` | ready | 26 | 0 | 99 |
| `apps/p2/plugins/ports/tool.ts` | caution | 113 | 1 | 85 |
| `apps/p2/plugins/scope-prompt/commands.tsx` | keep | 31 | 0 | 98 |
| `apps/p2/plugins/scope-prompt/message.ts` | ready | 32 | 4 | 97 |
| `apps/p2/plugins/sessions/copy.ts` | ready | 35 | 2 | 86 |
| `apps/p2/plugins/sessions/locks.ts` | ready | 53 | 1 | 93 |
| `apps/p2/plugins/sessions/worker.ts` | ready | 114 | 0 | 83 |
| `apps/p2/plugins/subagents/tools.ts` | ready | 636 | 9 | 62 |
| `apps/p2/plugins/telemetry/server.ts` | ready | 127 | 0 | 74 |
| `apps/p2/plugins/views/annotate.tsx` | keep | 414 | 0 | 69 |
| `apps/p2/plugins/views/sheet.tsx` | keep | 196 | 0 | 87 |
| `packages/chord/src/web/` | caution | 404 | 6 | 59 |
| `apps/p2/plugins/artifacts/store.ts` | ready | 225 | 4 | 61 |
| `apps/p2/plugins/artifacts/web.tsx` | keep | 272 | 0 | 82 |
| `apps/p2/plugins/codemode/calls.ts` | caution | 75 | 1 | 80 |
| `apps/p2/plugins/coding-tools/tui.ts` | ready | 17 | 0 | 100 |
| `apps/p2/plugins/dev-tools/worker.ts` | ready | 29 | 0 | 96 |
| `apps/p2/plugins/devices/server.ts` | ready | 202 | 0 | 82 |
| `apps/p2/plugins/envs/web.tsx` | keep | 15 | 0 | 100 |
| `apps/p2/plugins/familiar/worker.ts` | caution | 160 | 1 | 83 |
| `apps/p2/plugins/scope-prompt/Toggle.tsx` | keep | 27 | 0 | 98 |
| `apps/p2/plugins/scope-prompt/web.tsx` | keep | 16 | 0 | 100 |
| `apps/p2/plugins/sessions/tui-move.ts` | ready | 147 | 2 | 84 |
| `apps/p2/plugins/sharing/commands.tsx` | keep | 204 | 0 | 84 |
| `apps/p2/plugins/views/layout-store.ts` | keep | 73 | 0 | 81 |
| `apps/p3/plugins/terminals/ghostty.ts` | caution | 686 | 2 | 57 |
| `apps/p3/plugins/things/contract.web.tsx` | keep | 152 | 0 | 67 |
| `packages/chord/src/data/` | caution | 516 | 25 | 44 |
| `packages/schema/src/types.ts` | ready | 19 | 0 | 85 |
| `apps/p2/plugins/agent-plugins/skills/writing-p2-plugins/example/counter/worker.ts` | ready | 37 | 0 | 94 |
| `apps/p2/plugins/agent-plugins/worker.ts` | ready | 25 | 1 | 95 |
| `apps/p2/plugins/agent/web.tsx` | keep | 8 | 0 | 100 |
| `apps/p2/plugins/artifacts/worker.ts` | ready | 57 | 0 | 88 |
| `apps/p2/plugins/chat/model-choice.ts` | ready | 25 | 3 | 96 |
| `apps/p2/plugins/codemode/tui.ts` | ready | 10 | 0 | 100 |
| `apps/p2/plugins/codemode/web.tsx` | keep | 8 | 0 | 100 |
| `apps/p2/plugins/coding-tools/web.tsx` | keep | 8 | 0 | 100 |
| `apps/p2/plugins/coding-tools/worker.ts` | ready | 31 | 0 | 95 |
| `apps/p2/plugins/conversations/worker.ts` | ready | 252 | 0 | 75 |
| `apps/p2/plugins/dev-tools/server.ts` | ready | 10 | 0 | 99 |
| `apps/p2/plugins/discord/BotsSheet.tsx` | keep | 287 | 0 | 80 |
| `apps/p2/plugins/envs/server.ts` | ready | 223 | 1 | 76 |
| `apps/p2/plugins/envs/worker.ts` | ready | 41 | 0 | 92 |
| `apps/p2/plugins/fit-images/worker.ts` | ready | 9 | 0 | 100 |
| `apps/p2/plugins/history/web.tsx` | keep | 8 | 0 | 100 |
| `apps/p2/plugins/models/provider-config.ts` | caution | 348 | 1 | 70 |
| `apps/p2/plugins/powershell/tui.ts` | ready | 9 | 0 | 100 |
| `apps/p2/plugins/powershell/web.tsx` | keep | 9 | 0 | 100 |
| `apps/p2/plugins/proxy-marker/server.ts` | ready | 5 | 0 | 100 |
| `apps/p2/plugins/rollups/worker.ts` | ready | 139 | 0 | 80 |
| `apps/p2/plugins/scope-prompt/worker.ts` | ready | 36 | 0 | 92 |
| `apps/p2/plugins/send-file/tool.ts` | caution | 62 | 1 | 86 |
| `apps/p2/plugins/send-file/web.tsx` | keep | 8 | 0 | 100 |
| `apps/p2/plugins/sessions/sidebar-settings.ts` | ready | 50 | 1 | 89 |
| `apps/p2/plugins/subagents/web.tsx` | keep | 12 | 0 | 100 |
| `apps/p2/plugins/telemetry/tool.ts` | caution | 117 | 1 | 82 |
| `apps/p2/plugins/terminals/worker.ts` | ready | 50 | 0 | 90 |
| `apps/p2/plugins/views/commands.tsx` | keep | 209 | 0 | 82 |
| `apps/p2/plugins/views/tui.ts` | ready | 9 | 0 | 100 |
| `apps/p2/plugins/views/worker.ts` | ready | 201 | 0 | 68 |
| `apps/p2/plugins/workspace/environment.ts` | caution | 803 | 1 | 41 |
| `apps/p3/plugins/files/files-view.tsx` | keep | 356 | 0 | 60 |
| `packages/telemetry/src/memory.ts` | ready | 429 | 2 | 64 |
| `packages/tui/src/autocomplete.ts` | caution | 682 | 1 | 41 |
| `apps/p2/plugins/agent/worker.ts` | ready | 20 | 0 | 96 |
| `apps/p2/plugins/codemode/contract.ts` | ready | 3 | 0 | 98 |
| `apps/p2/plugins/conversations/server.ts` | ready | 224 | 0 | 63 |
| `apps/p2/plugins/dev-tools/contract.ts` | ready | 24 | 0 | 95 |
| `apps/p2/plugins/discord/fleet.ts` | caution | 157 | 1 | 67 |
| `apps/p2/plugins/history/worker.ts` | ready | 14 | 0 | 96 |
| `apps/p2/plugins/login/web.tsx` | keep | 356 | 0 | 78 |
| `apps/p2/plugins/mcp/transports.ts` | caution | 89 | 2 | 75 |
| `apps/p2/plugins/ports/worker.ts` | ready | 18 | 0 | 96 |
| `apps/p2/plugins/powershell/activity.tsx` | keep | 5 | 0 | 98 |
| `apps/p2/plugins/prompt/web.tsx` | keep | 2 | 0 | 100 |
| `apps/p2/plugins/radius/login.ts` | ready | 23 | 0 | 95 |
| `apps/p2/plugins/rollups/server.ts` | ready | 240 | 0 | 74 |
| `apps/p2/plugins/scope-prompt/contract.ts` | ready | 13 | 0 | 97 |
| `apps/p2/plugins/search/server.ts` | ready | 185 | 0 | 80 |
| `apps/p2/plugins/sessions/command-session.tsx` | keep | 47 | 0 | 88 |
| `apps/p2/plugins/sharing/web.tsx` | keep | 312 | 0 | 79 |
| `apps/p2/plugins/terminals/envs.ts` | ready | 3 | 0 | 98 |
| `apps/p2/plugins/terminals/ghostty.ts` | caution | 750 | 2 | 52 |
| `apps/p2/plugins/terminals/log-preload.ts` | ready | 3 | 0 | 100 |
| `apps/p2/plugins/tree/branch-target.ts` | ready | 20 | 2 | 95 |
| `apps/p2/plugins/views/display.ts` | ready | 19 | 1 | 94 |
| `apps/p2/plugins/workspace/tabs.ts` | ready | 23 | 2 | 95 |
| `apps/p2/src/web/command-menu/` | keep | 821 | 0 | 53 |
| `packages/durable/src/storage/jsonl/` | caution | 874 | 5 | 43 |
| `apps/p2/plugins/agent-plugins/skills/writing-p2-plugins/example/counter/contract.ts` | ready | 10 | 0 | 95 |
| `apps/p2/plugins/artifacts/server.ts` | ready | 263 | 0 | 78 |
| `apps/p2/plugins/artifacts/use-artifacts.ts` | ready | 11 | 1 | 95 |
| `apps/p2/plugins/chat-mode/display.ts` | ready | 13 | 0 | 95 |
| `apps/p2/plugins/discord/LinkSheet.tsx` | keep | 533 | 0 | 78 |
| `apps/p2/plugins/discord/held.ts` | keep | 7 | 0 | 95 |
| `apps/p2/plugins/discord/worker.ts` | ready | 384 | 1 | 68 |
| `apps/p2/plugins/locations/contract.worker.ts` | ready | 12 | 0 | 95 |
| `apps/p2/plugins/models/credentials.ts` | caution | 163 | 1 | 76 |
| `apps/p2/plugins/projects/server.ts` | ready | 358 | 0 | 66 |
| `apps/p2/plugins/sessions/lock-worker.ts` | ready | 43 | 2 | 87 |
| `apps/p2/plugins/settings/sections.ts` | ready | 8 | 0 | 97 |
| `apps/p2/plugins/settings/server.ts` | ready | 28 | 0 | 91 |
| `apps/p2/plugins/sharing/durations.ts` | ready | 20 | 1 | 93 |
| `apps/p2/plugins/sharing/links.ts` | ready | 20 | 3 | 93 |
| `apps/p2/plugins/subagents/contract.web.ts` | ready | 5 | 1 | 97 |
| `apps/p2/plugins/telemetry/worker.ts` | ready | 17 | 0 | 93 |
| `apps/p2/plugins/voice/playback.ts` | caution | 309 | 1 | 72 |
| `packages/agent/src/agent-loop.ts` | caution | 775 | 5 | 52 |
| `packages/coding-agent/src/core/tools/renderers/` | caution | 899 | 3 | 51 |
| `packages/coding-agent/src/package-manager-cli.ts` | ready | 1128 | 3 | 53 |
| `packages/durable/src/types.ts` | ready | 904 | 0 | 58 |
| `apps/p2/plugins/artifacts/inline-size.ts` | keep | 16 | 0 | 92 |
| `apps/p2/plugins/chat/commands.tsx` | keep | 250 | 0 | 74 |
| `apps/p2/plugins/chat/shell.ts` | ready | 252 | 1 | 69 |
| `apps/p2/plugins/mcp/credentials.ts` | caution | 63 | 1 | 81 |
| `apps/p2/plugins/mcp/worker.ts` | ready | 235 | 0 | 70 |
| `apps/p2/plugins/sessions/project-commands.tsx` | keep | 297 | 0 | 77 |
| `apps/p2/plugins/tree/worker.ts` | ready | 305 | 0 | 66 |
| `apps/p3/plugins/terminals/ghostty-screen.tsx` | keep | 875 | 0 | 65 |
| `packages/mcp/src/client.ts` | caution | 549 | 1 | 55 |
| `apps/p2/plugins/discord/server.ts` | ready | 275 | 0 | 66 |
| `apps/p2/plugins/envs/DirectoryPicker.tsx` | keep | 438 | 0 | 66 |
| `apps/p2/plugins/envs/contract.web.tsx` | keep | 1 | 0 | 94 |
| `apps/p2/plugins/models/model-config.ts` | caution | 368 | 1 | 70 |
| `apps/p2/plugins/sessions/contract.web.tsx` | keep | 21 | 0 | 88 |
| `apps/p2/plugins/sessions/tui.ts` | caution | 1047 | 1 | 47 |
| `apps/p2/plugins/views/tool.ts` | ready | 238 | 1 | 72 |
| `apps/p2/plugins/voice/web.tsx` | keep | 497 | 0 | 72 |
| `apps/p2/plugins/workspace/file.tsx` | keep | 392 | 0 | 66 |
| `packages/chord/src/node/surfaces/` | caution | 683 | 14 | 44 |
| `packages/chord/src/state/` | caution | 783 | 12 | 43 |
| `packages/env/src/remote-env.ts` | caution | 865 | 2 | 43 |
| `apps/p2/plugins/artifacts/panes.tsx` | keep | 347 | 0 | 66 |
| `apps/p2/plugins/scope-prompt/Overlay.tsx` | keep | 384 | 0 | 69 |
| `apps/p2/plugins/sessions/agent-actions.ts` | ready | 21 | 3 | 88 |
| `apps/p2/plugins/sessions/commands.tsx` | keep | 402 | 0 | 71 |
| `packages/coding-agent/src/core/compaction/` | caution | 1171 | 22 | 39 |
| `packages/durable/src/storage/store/` | caution | 1051 | 17 | 45 |
| `packages/evals/evals/` | caution | 876 | 3 | 46 |
| `apps/p2/plugins/mcp/sign-in.ts` | caution | 271 | 1 | 68 |
| `apps/p2/plugins/settings/web.tsx` | keep | 566 | 0 | 68 |
| `apps/p2/plugins/telemetry/traces.tsx` | keep | 351 | 0 | 61 |
| `apps/p2/plugins/voice/server.ts` | ready | 403 | 0 | 62 |
| `apps/p2/plugins/artifacts/tool.ts` | caution | 307 | 1 | 66 |
| `apps/p2/plugins/discord/bot.ts` | caution | 211 | 1 | 66 |
| `apps/p2/plugins/login/logins.ts` | caution | 296 | 1 | 68 |
| `packages/agent/src/agent.ts` | caution | 497 | 1 | 45 |
| `apps/p2/plugins/prompt/worker.ts` | ready | 364 | 1 | 63 |
| `apps/p2/plugins/views/contract.web.ts` | ready | 13 | 0 | 83 |
| `apps/p2/plugins/voice/engine.ts` | caution | 974 | 2 | 35 |
| `packages/chord/src/node/tui/` | caution | 1042 | 16 | 35 |
| `apps/p2/plugins/envs/sandbox/` | caution | 466 | 0 | 43 |
| `packages/ai/catalog/providers/` | caution | 1816 | 8 | 40 |
| `apps/p2/plugins/chat/tui.ts` | caution | 1054 | 1 | 37 |
| `apps/p2/plugins/radius/brain.ts` | caution | 1015 | 8 | 30 |
| `apps/p2/plugins/chat/draft-editor.tsx` | keep | 607 | 0 | 53 |
| `packages/durable/src/storage/sqlite/` | caution | 1423 | 23 | 28 |
| `apps/p2/plugins/envs/manager.ts` | caution | 439 | 1 | 52 |
| `apps/p2/src/tui/theme/` | caution | 1360 | 14 | 26 |
| `packages/coding-agent/src/core/export-html/vendor/` | caution | 1279 | 0 | 0 |
| `packages/tui/src/tui-alt-screen.ts` | caution | 1637 | 1 | 27 |
| `packages/tui/src/tui.ts` | caution | 1221 | 10 | 26 |
| `apps/p2/src/tui/` | caution | 1330 | 29 | 22 |
| `apps/p2/src/web/elanor-extra/` | keep | 1119 | 0 | 47 |
| `packages/durable/src/tools/` | caution | 1275 | 28 | 17 |
| `apps/p3/plugins/things/store.ts` | caution | 1186 | 1 | 38 |
| `packages/durable/src/codemode/` | caution | 1371 | 11 | 24 |
| `packages/coding-agent/src/modes/rpc/` | caution | 1240 | 4 | 25 |
| `packages/ai/src/models.ts` | caution | 1060 | 7 | 24 |
| `packages/chord/src/surfaces/` | caution | 1252 | 30 | 21 |
| `packages/chord/src/sync/` | caution | 1012 | 24 | 14 |
| `packages/mcp/src/transports/` | caution | 908 | 11 | 17 |
| `packages/coding-agent/src/extensions/codemode/` | caution | 1213 | 9 | 19 |
| `packages/coding-agent/src/extensions/llama/` | caution | 1481 | 9 | 16 |
| `apps/p2/plugins/sessions/server.ts` | caution | 711 | 0 | 50 |
| `apps/p2/plugins/terminals/main.ts` | caution | 720 | 0 | 41 |
| `apps/p2/scripts/` | caution | 1764 | 11 | 3 |
| `scripts/` | caution | 7635 | 22 | 0 |
| `apps/p2/src/web/activity/` | keep | 1447 | 0 | 14 |
| `apps/p3/src/api/v1/` | keep | 984 | 0 | 31 |
| `packages/chord/src/delta/` | caution | 3447 | 20 | 0 |
| `packages/chord/src/jobs/` | caution | 1814 | 13 | 13 |
| `packages/tui/src/components/` | caution | 4467 | 22 | 0 |
| `apps/p2/plugins/sessions/web.tsx` | keep | 858 | 0 | 47 |
| `packages/ai/src/utils/` | caution | 2280 | 88 | 0 |
| `packages/chord/src/node/plugins/` | caution | 2293 | 22 | 0 |
| `packages/chord/src/node/workers/` | caution | 1455 | 15 | 13 |
| `packages/coding-agent/src/cli/` | caution | 1736 | 33 | 6 |
| `packages/chord/src/documents/` | caution | 1712 | 18 | 10 |
| `packages/chord/src/link/` | caution | 1856 | 25 | 0 |
| `packages/chord/src/node/http/` | caution | 1991 | 31 | 0 |
| `packages/codemode/src/runtime/` | caution | 1517 | 10 | 9 |
| `packages/coding-agent/src/core/export-html/` | caution | 2172 | 6 | 0 |
| `apps/p2/src/hosts/` | blocked | 6237 | 0 | 0 |
| `packages/coding-agent/src/core/tools/` | caution | 3247 | 68 | 0 |
| `packages/coding-agent/src/utils/` | caution | 3069 | 90 | 0 |
| `apps/p2/plugins/sessions/sidebar/` | keep | 2230 | 0 | 8 |
| `apps/p2/src/runtime/` | keep | 6035 | 0 | 0 |
| `apps/p3/bench/` | caution | 1424 | 2 | 0 |
| `packages/chord/src/host/` | caution | 10461 | 102 | 0 |
| `packages/chord/src/node/app/` | caution | 3147 | 44 | 0 |
| `packages/chord/src/remote/` | caution | 2802 | 14 | 0 |
| `packages/chord/src/store/` | caution | 7533 | 173 | 0 |
| `packages/durable/src/env/` | caution | 1937 | 13 | 0 |
| `packages/durable/src/harness/` | caution | 9283 | 90 | 0 |
| `packages/durable/src/storage/` | caution | 2036 | 4 | 0 |
| `apps/p2/src/tui/components/` | caution | 2934 | 38 | 0 |
| `packages/coding-agent/src/core/` | caution | 19388 | 183 | 0 |
| `packages/coding-agent/src/modes/interactive/components/` | caution | 10010 | 73 | 0 |
| `packages/coding-agent/src/modes/interactive/theme/` | caution | 1794 | 37 | 0 |
| `packages/durable/src/session/` | caution | 3613 | 29 | 0 |
| `apps/p2/plugins/envs/EnvsPanel.tsx` | keep | 1170 | 0 | 34 |
| `apps/p2/src/web/` | keep | 6938 | 0 | 0 |
| `packages/chord/src/contracts/` | caution | 1791 | 63 | 0 |
| `packages/coding-agent/src/core/extensions/` | blocked | 3642 | 0 | 0 |
| `packages/coding-agent/src/extensions/mcp/` | caution | 3166 | 24 | 0 |
| `packages/coding-agent/src/modes/interactive/` | caution | 7127 | 19 | 0 |
| `packages/durable/src/testing/` | caution | 3236 | 9 | 0 |
| `apps/p2/plugins/terminals/Terminal.tsx` | keep | 1358 | 0 | 29 |
| `packages/ai/src/api/` | blocked | 12066 | 0 | 0 |
| `packages/ai/src/providers/` | caution | 3513 | 80 | 0 |
| `apps/p2/plugins/workspace/Workspace.tsx` | keep | 1201 | 0 | 21 |
| `packages/ai/src/auth/oauth/` | blocked | 2681 | 0 | 0 |
| `apps/p2/plugins/chat/web.tsx` | keep | 1824 | 0 | 19 |

157 of these units have no port on purpose (6 blocked, 151 kept in the original), so 674 units are left to port:

- `packages/ai/src/env-api-keys.ts`: blocked, Uses dynamic code (eval, new Function or computed imports)
- `packages/chord/src/react/`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/tree/entry-in-view.ts`: keep, UI code: keep in the original language
- `apps/p3/plugins/layout/pane-chips.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/chrome/top-bar.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/target-view.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/transcript/earlier.ts`: keep, UI code: keep in the original language
- `apps/p3/plugins/chrome/corner-menu.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/sessions/new-session.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/transcript/entries.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/transcript/session-view.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/transcript/transcript-pane.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/canvas/board-view.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/terminals/terminals-view.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/who-is-here.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/transcript/composer.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/canvas/toolbar.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/chrome/frame.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/layout/pane-layout.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/invite-dialog.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/settings-view.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/what-is-here.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/chrome/view-boundary.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/environments/contract.web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/layout/pane-splits.tsx`: keep, UI code: keep in the original language
- `apps/p3/src/web/`: keep, UI code: keep in the original language
- `apps/p3/plugins/checklist/checklist-view.tsx`: keep, UI code: keep in the original language
- `apps/p2/src/hosts/web/`: keep, UI code: keep in the original language
- `apps/p3/plugins/canvas/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/checklist/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/environments/machine-view.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/environments/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/files/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/notes/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/terminals/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/add-thing.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/navigator.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/transcript/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/artifacts/local-item.ts`: keep, UI code: keep in the original language
- `apps/p2/plugins/familiar/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/terminals/new-terminal.ts`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/pane-kit.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/canvas/drawing.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/canvas/motion-hooks.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/chrome/connection.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/chrome/me-page.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/harness/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/layout/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/notes/notes-view.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/prompt/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/providers/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/sessions/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/tools/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/discord/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/ports/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/send-file/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/subagents/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/terminals/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/chrome/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/use-page.ts`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/who-may.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/chat-mode/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/coding-tools/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/settings/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/telemetry/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/panes.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/artifacts/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/codemode/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/devices/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/history/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/web-shell/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/web-shell/web.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/layout/contract.web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/agent-plugins/skills/writing-p2-plugins/example/counter/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/conversations/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/conversations/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/logs/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/ports/PortsPanel.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/scope-prompt/mode.ts`: keep, UI code: keep in the original language
- `apps/p2/plugins/sessions/BranchSheet.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/sessions/SessionSheet.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/subagents/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/terminals/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/tree/TreePanel.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/workspace/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/agent/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/chat/model-screens.ts`: keep, UI code: keep in the original language
- `apps/p2/plugins/ports/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/terminals/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/tree/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/Workbench.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/workspace/commands.tsx`: keep, UI code: keep in the original language
- `packages/ai/src/auth/`: blocked, Uses dynamic code (eval, new Function or computed imports)
- `apps/p2/plugins/artifacts/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/envs/SecretsSection.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/mcp/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/scope-prompt/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/annotate.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/sheet.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/artifacts/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/envs/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/scope-prompt/Toggle.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/scope-prompt/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/sharing/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/layout-store.ts`: keep, UI code: keep in the original language
- `apps/p3/plugins/things/contract.web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/agent/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/codemode/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/coding-tools/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/discord/BotsSheet.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/history/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/powershell/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/send-file/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/subagents/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/views/commands.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/files/files-view.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/login/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/powershell/activity.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/prompt/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/sessions/command-session.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/sharing/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/src/web/command-menu/`: keep, UI code: keep in the original language
- `apps/p2/plugins/discord/LinkSheet.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/discord/held.ts`: keep, UI code: keep in the original language
- `apps/p2/plugins/artifacts/inline-size.ts`: keep, UI code: keep in the original language
- `apps/p2/plugins/chat/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/sessions/project-commands.tsx`: keep, UI code: keep in the original language
- `apps/p3/plugins/terminals/ghostty-screen.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/envs/DirectoryPicker.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/envs/contract.web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/sessions/contract.web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/voice/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/workspace/file.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/artifacts/panes.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/scope-prompt/Overlay.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/sessions/commands.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/settings/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/telemetry/traces.tsx`: keep, UI code: keep in the original language
- `apps/p2/plugins/chat/draft-editor.tsx`: keep, UI code: keep in the original language
- `apps/p2/src/web/elanor-extra/`: keep, UI code: keep in the original language
- `apps/p2/src/web/activity/`: keep, UI code: keep in the original language
- `apps/p3/src/api/v1/`: keep, UI code: keep in the original language
- `apps/p2/plugins/sessions/web.tsx`: keep, UI code: keep in the original language
- `apps/p2/src/hosts/`: blocked, Uses dynamic code (eval, new Function or computed imports)
- `apps/p2/plugins/sessions/sidebar/`: keep, UI code: keep in the original language
- `apps/p2/src/runtime/`: keep, UI code: keep in the original language
- `apps/p2/plugins/envs/EnvsPanel.tsx`: keep, UI code: keep in the original language
- `apps/p2/src/web/`: keep, UI code: keep in the original language
- `packages/coding-agent/src/core/extensions/`: blocked, `jiti` has no Rust equivalent
- `apps/p2/plugins/terminals/Terminal.tsx`: keep, UI code: keep in the original language
- `packages/ai/src/api/`: blocked, Uses dynamic code (eval, new Function or computed imports)
- `apps/p2/plugins/workspace/Workspace.tsx`: keep, UI code: keep in the original language
- `packages/ai/src/auth/oauth/`: blocked, Uses dynamic code (eval, new Function or computed imports)
- `apps/p2/plugins/chat/web.tsx`: keep, UI code: keep in the original language

Regenerate with `rust-anything map --write`. Commit this file: when the original changes upstream, the next map marks every port whose recording it outdated.
