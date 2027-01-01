<script module lang="ts">
  // T3 Code 890b3d083543, packages/shared/src/changedFileKind.ts
  const GENERATED_FILES = new Set([
    // Yarn's Plug'n'Play loader, rewritten with yarn.lock.
    ".pnp.cjs",
    ".pnp.js",
    ".pnp.loader.mjs",
    ".terraform.lock.hcl",
    "berksfile.lock",
    "buf.lock",
    "bun.lock",
    "bun.lockb",
    "cargo.lock",
    "cartfile.resolved",
    "chart.lock",
    "composer.lock",
    "conan.lock",
    "conda-lock.yml",
    "deno.lock",
    "devbox.lock",
    "devenv.lock",
    "flake.lock",
    "foundry.lock",
    "gemfile.lock",
    "gems.locked",
    "generated-uniwind-default-theme-variables.json",
    "generated-uniwind-theme-names.json",
    "generated-uniwind-themes.css",
    "go.sum",
    "go.work.sum",
    "gradle.lockfile",
    "gradlew",
    "gradlew.bat",
    "jsonnetfile.lock.json",
    "lake-manifest.json",
    "lint-baseline.xml",
    "mise.lock",
    "mix.lock",
    "module.bazel.lock",
    "mvnw",
    "mvnw.cmd",
    "next-env.d.ts",
    "npm-shrinkwrap.json",
    "package-lock.json",
    "package.resolved",
    "packages-lock.json",
    "packages.lock.json",
    "paket.lock",
    "pdm.lock",
    "pipfile.lock",
    "pixi.lock",
    "pnpm-lock.yaml",
    "podfile.lock",
    "poetry.lock",
    "policyfile.lock.json",
    "pubspec.lock",
    "rebar.lock",
    "renv.lock",
    "shard.lock",
    "stack.yaml.lock",
    "symfony.lock",
    "uniwind-types.d.ts",
    "uv.lock",
    "verification-metadata.xml",
    "worker-configuration.d.ts",
    "yarn.lock",
  ]);
  // Unity writes a `.meta` file beside every asset. Other tools use that suffix for files people edit.
  const UNITY_META_PATH = /(^|\/)(Assets|Packages)\/.+\.meta$/;
  // Yarn downloads itself and its plugins here, and writes the editor SDKs. `.yarn/patches` holds edits
  // people make.
  const YARN_DOWNLOAD_PATH = /(^|\/)\.yarn\/(?:(?:releases|plugins)\/.+\.[cm]?js|sdks\/.+)$/;
  const PYLOCK_NAME = /^pylock(?:\.[^.]+)?\.toml$/;
  // With gitBranchLockfile, pnpm writes e.g. pnpm-lock.fix!search.v2.yaml for fix/search.v2.
  const PNPM_BRANCH_LOCKFILE = /^pnpm-lock\..+\.yaml$/;
  const GENERATED_NAME =
    /(^zz_generated\.|^models_gen\.go$|\.generated\.|\.gen\.|\.(g|freezed)\.dart$|\.designer\.(cs|vb)$|\.g(\.i)?\.cs$|\.pb\.((gw|validate)\.)?go$|\.connect\.go$|_easyjson\.go$|\.sql\.go$|_templ\.go$|\.twirp\.go$|_generated\.(go|h|rs|swift|dart)$|\.(pb|grpc)\.swift$|\.pb(grpc|enum|json|server)?\.dart$|_pb2(_grpc)?\.pyi?$|_pb\.(js|ts|d\.ts|rb)$|\.pb-c\.[ch]$|\.pb\.(cc|h)$|\.tsbuildinfo$|\.min\.([cm]?js|css)$|\.([cm]?js|jsx|d\.[cm]?ts|css)\.map$)/i;
  const GENERATED_DIRS = new Set(["__generated__", "_generated", "generated"]);
  // The schema state Entity Framework and Drizzle Kit write beside each migration, and the dump Rails
  // rewrites after one (`db/queue_schema.rb` for an extra database).
  const MIGRATION_SNAPSHOT_PATH =
    /ContextModelSnapshot\.cs$|(^|\/)meta\/(?:\d{4,}_snapshot|_journal)\.json$|(^|\/)\d{14}_[^/]+\/snapshot\.json$|(^|\/)db\/(?:\w+_)?(?:schema\.rb|structure\.sql)$/;
  // Android's Room exports each database version, such as `schemas/com.shop.AppDatabase/3.json`.
  const ROOM_SCHEMA_PATH = /(^|\/)schemas\/\w+(?:\.\w+)+\/\d+\.json$/;
  // `cargo sqlx prepare` saves one file per query for offline builds.
  const SQLX_QUERY_PATH = /(^|\/)\.sqlx\/query-[\da-f]+\.json$/;
  // Flutter regenerates these files when the desktop plugin list changes.
  const FLUTTER_PLUGIN_PATH =
    /(^|\/)(?:(?:linux|windows)\/flutter\/(?:generated_plugin_registrant\.(?:cc|h)|generated_plugins\.cmake)|macos\/Flutter\/GeneratedPluginRegistrant\.swift)$/;

  const MOCK_NAME = /(\.snap$|\.(mocks?|fixtures?|stubs?|fakes?)\.[^.]+$|_(mocks?|fakes?)\.go$)/i;
  // Verify and ApprovalTests snapshots. Case-sensitive: `Order.Approved.cs` is a C# partial class.
  const DOTNET_SNAPSHOT_NAME = /\.(approved|verified)\.(cs|csv|html|json|md|sql|txt|xml|ya?ml)$/;
  // Case-sensitive after the prefix: `MockClock.ts` is a mock, `Mockup.ts` is not.
  const MOCK_PREFIX = /^([Mm]ocks?|[Ff]ixtures?|[Ss]tubs?|[Ff]akes?)([-_.A-Z]|$)/;
  const JS_TEST_SUPPORT = /(?:(?:^|[._-])test[-_]?fixtures?|\.testkit)\.(?:[cm]?[jt]s|[jt]sx)$/i;
  // Without a separator the capital T matters: userTestFixtures.ts, but not contestFixtures.ts.
  const JS_CAMEL_TEST_FIXTURE = /TestFixtures?\.(?:[cm]?[jt]s|[jt]sx)$/;
  // Playwright keeps a test file's snapshots in a folder beside it, such as `home.spec.ts-snapshots/`.
  const PLAYWRIGHT_SNAPSHOT_DIR = /\.(?:test|spec)\.[cm]?[jt]sx?-snapshots$/;
  const MOCK_DIRS = new Set([
    "__fixtures__",
    "__image_snapshots__",
    "__mocks__",
    "__screenshots__",
    "__snapshots__",
    "fakes",
    "fixture",
    "fixtures",
    "mock",
    "mocks",
    "stubs",
    "testdata",
    "testfixtures",
  ]);

  // `API_SPEC.md` is a specification, `user_spec.rb` is a test.
  const TEST_NAME =
    /(\.(test|spec|e2e|eval|stories)\.[^.]+$|\.(test|spec)-d\.[cm]?[jt]sx?$|\.(cy|story)\.[cm]?[jt]sx?$|_tests?\.[^.]+$|_spec\.(?!(mdx?|markdown|mdown|mkd|rst|adoc|txt)$)[^.]+$|^test_.+\.py$|^tests\.(py|rs)$|\.tftest\.(hcl|json)$|^conftest\.py$|^(vitest|jest)\.setup\.[^.]+$|^setupTests\.[cm]?[jt]sx?$|\.bats$|\.feature$|\.robot$|\.tests\.ps1$)/i;
  // Case-sensitive: `FooTest.java` is a test class, `Latest.java` is not. `NativeFooSpec.mm` is a
  // module interface, so only `Test` counts there.
  const CLASS_TEST_NAME = /Tests?\.(java|kt|kts|scala|groovy|cs|fs|vb|php|swift|mm?)$/;
  const CLASS_SPEC_NAME = /Spec\.(java|kt|kts|scala|groovy|cs|fs|vb|php|swift|m)$/;
  const CPP_FILE = /\.(cc|cpp|cxx|mm|h|hpp)$/i;
  const CPP_UNITTEST_NAME = /_unittests?\.[^.]+$/i;
  // `SVGTests.cpp` can be product code, so a C++ class name counts only inside a folder such as
  // `ut_host` or `UnitTests_Control`.
  const CPP_CLASS_TEST_NAME = /Tests?\.(cc|cpp|cxx)$/;
  const CPP_CLASS_TEST_DIR = /^(ut|ft|unittests|localtests)_/;
  const STANDALONE_JS_TEST = /^(test|spec)\.([cm]?[jt]s|[jt]sx)$/i;
  // Perl keeps its tests in `t/`, and tests only the author runs in `xt/`.
  const PERL_TEST_PATH = /(^|\/)x?t\/(?:.+\/)?[^/]+\.t$/;
  // Gradle source sets such as `src/androidTest/kotlin`. `src/speedTest/index.ts` can be product code.
  const GRADLE_TEST_PATH =
    /(^|\/)src\/[a-z]\w*Test\/(?:(?:assets|groovy|java|kotlin|res|resources|scala)\/|AndroidManifest\.xml$)/;
  const TEST_DIRS = new Set(["__tests__", "__test__", "cypress", "e2e", "evals", "test", "tests"]);
  // Rails keeps the code that writes integration tests in `generators/rails/integration_test/`.
  const INTEGRATION_TEST_PATH = /^(?:(?!generators\/)[^/]+\/)*(?:e2e-tests|integration[-_]tests?)\//i;
  // Test folders in Ruby and JS projects, but `.kiro/specs/login/requirements.md` is a specification.
  const SPEC_DIRS = new Set(["spec", "specs"]);
  const SPEC_DOC_NAME = /\.(mdx?|markdown|mdown|mkd|rst|adoc)$/i;
  // `spec/openapi.yaml` and `spec/swagger.json` are API contracts, but `spec/dummy/spec/openapi.yaml`
  // belongs to a test app.
  const OPENAPI_NAME = /(?:^|[._-])(?:openapi|swagger)\.(?:ya?ml|json)$/i;
  // Product code in Maven, Gradle and Kotlin Multiplatform projects, where `PodSpec.java` or a `spec`
  // package is a specification. Groovy and Scala test kits do keep `FooSpec` tests in `src/main`.
  const JVM_MAIN_SOURCE = /(^|\/)src\/(?:main|[a-z]\w*Main)\/(?:java|kotlin)\/.+\.(?:java|kts?)$/;

  // .NET keeps tests in a project beside the code, such as `Shop.Tests/` or `Shop.Api.IntegrationTests/`.
  const DOTNET_TEST_DIR = /\.(?:[A-Z][A-Za-z0-9]*)?Tests?$/;

  // Xcode names a test target's folder after its app, such as `ShopTests/` or `ShopUITests/`.
  const XCODE_TEST_PATH = /[^/]Tests\/.*\.(?:swift|mm?|h|plist)$/;

  const DOCS_NAME =
    /^(?:readme|changelog|contributing|authors|contributors|license|licence|copying|notice)$|\.(md|mdx|markdown|mdown|mkd|rst|adoc|txt)$/i;
  // `LICENSE-MIT`, `LICENSE-APACHE-2.0`. Case-sensitive: `license-check` is a script.
  const LICENSE_VARIANT_NAME = /^(?:LICEN[SC]E|Licen[sc]e|COPYING)[-_][\w-]+(?:\.\d+)*$/;
  // Plain-text files that tools read as config or input, not prose.
  const NOT_DOCS_NAME =
    /^(requirements.*|(dev|test)-requirements|constraints.*|CMakeLists|meson_options|conanfile|baseline-prof|robots|llms)\.txt$/i;
  const REQUIREMENTS_PATH = /(^|\/)requirements\/[^/]+\.txt$/i;
  // Tapioca writes these Ruby type files. People write the ones in `sorbet/rbi/shims`.
  const TAPIOCA_RBI_PATH = /(^|\/)sorbet\/rbi\/(?:gems|dsl|annotations)\/.+\.rbi$/;

  /**
   * Sorts a changed file by its path alone, using common naming conventions. Lockfiles and build
   * output count as generated, and test support (mocks, fixtures, snapshots) is kept apart from the
   * tests themselves, and prose (Markdown, plain text) is its own kind, so a reviewer can see how much of a change is logic.
   */
  export function isTestChangedFile(path: string): boolean {
    const kind = classifyChangedFile(path);
    return kind === "tests" || kind === "mocks";
  }

  function isCppTest(name: string, lowerCaseDirs: ReadonlyArray<string>): boolean {
    if (!CPP_FILE.test(name)) return false;
    return (
      CPP_UNITTEST_NAME.test(name) ||
      lowerCaseDirs.includes("unittests") ||
      (CPP_CLASS_TEST_NAME.test(name) && lowerCaseDirs.some((dir) => CPP_CLASS_TEST_DIR.test(dir)))
    );
  }

  // `go mod vendor` copies modules under their host, such as `vendor/github.com/spf13/cobra/`. Only
  // `.go` files count: a folder such as `vendor/acme.ui/` can hold product code in another language.
  const GO_VENDOR_PATH = /(^|\/)vendor\/(?:modules\.txt$|[a-z\d.-]+\.[a-z]+\/.+\.go$)/;

  // Paths come from Git, where `/` is the only separator and `\` is a legal filename character.
  function classifyChangedFile(path: string) {
    const segments = path.split("/");
    const name = segments.pop() ?? "";
    const dirs = segments.map((segment) => segment.toLowerCase());
    const inDir = (set: ReadonlySet<string>) => dirs.some((dir) => set.has(dir));
    if (
      GENERATED_FILES.has(name.toLowerCase()) ||
      PYLOCK_NAME.test(name) ||
      PNPM_BRANCH_LOCKFILE.test(name) ||
      GENERATED_NAME.test(name) ||
      name === "wire_gen.go" ||
      YARN_DOWNLOAD_PATH.test(path) ||
      inDir(GENERATED_DIRS)
    )
      return "generated";
    if (TAPIOCA_RBI_PATH.test(path)) return "generated";
    if (
      MOCK_NAME.test(name) ||
      DOTNET_SNAPSHOT_NAME.test(name) ||
      MOCK_PREFIX.test(name) ||
      JS_TEST_SUPPORT.test(name) ||
      JS_CAMEL_TEST_FIXTURE.test(name) ||
      dirs.some((dir) => PLAYWRIGHT_SNAPSHOT_DIR.test(dir)) ||
      inDir(MOCK_DIRS)
    )
      return "mocks";
    if (
      TEST_NAME.test(name) ||
      CLASS_TEST_NAME.test(name) ||
      STANDALONE_JS_TEST.test(name) ||
      inDir(TEST_DIRS) ||
      (!JVM_MAIN_SOURCE.test(path) &&
        (CLASS_SPEC_NAME.test(name) ||
          (inDir(SPEC_DIRS) &&
            !SPEC_DOC_NAME.test(name) &&
            !(
              OPENAPI_NAME.test(name) &&
              dirs.findIndex((dir) => SPEC_DIRS.has(dir)) === dirs.length - 1
            )))) ||
      segments.some((segment) => DOTNET_TEST_DIR.test(segment)) ||
      PERL_TEST_PATH.test(path) ||
      GRADLE_TEST_PATH.test(path) ||
      XCODE_TEST_PATH.test(path) ||
      isCppTest(name, dirs)
    )
      return "tests";
    if (GO_VENDOR_PATH.test(path)) return "generated";
    // After mocks and tests, so a snapshot in a fixture folder stays test support.
    if (MIGRATION_SNAPSHOT_PATH.test(path)) return "generated";
    if (ROOM_SCHEMA_PATH.test(path)) return "generated";
    if (SQLX_QUERY_PATH.test(path)) return "generated";
    if (
      (DOCS_NAME.test(name) || LICENSE_VARIANT_NAME.test(name)) &&
      !NOT_DOCS_NAME.test(name) &&
      !REQUIREMENTS_PATH.test(path)
    )
      return "docs";
    if (UNITY_META_PATH.test(path)) return "generated";
    // After docs, so prose in these folders stays visible when tests are hidden.
    if (INTEGRATION_TEST_PATH.test(path)) return "tests";
    if (FLUTTER_PLUGIN_PATH.test(path)) return "generated";
    return "code";
  }

  type Line = { code: string; kind: 'add'|'remove'|'context'|'hunk'; old?: number; next?: number; index: number }
  type Row = { left?: Line; right?: Line; wide?: Line }

  function parsePatch(text: string) {
    const lines: Line[] = []
    let before = 0, after = 0, inHunk = false
    const source = text.split(/\r?\n/)
    for (let index = 0; index < source.length; index++) {
      const raw = source[index]
      const hunk = raw.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)/)
      if (hunk) {
        before = Number(hunk[1])
        after = Number(hunk[2])
        inHunk = true
        if (lines.length || before > 1 || after > 1) lines.push({kind:'hunk', code:raw, index})
      } else if (inHunk && raw) {
        const code = raw.slice(1)
        if (raw[0] === '+') lines.push({code,kind:'add',next:after++,index})
        else if (raw[0] === '-') lines.push({code,kind:'remove',old:before++,index})
        else if (raw[0] === ' ') lines.push({code,kind:'context',old:before++,next:after++,index})
        else if (raw[0] === '\\') lines.push({code:raw,kind:'hunk',index})
      }
    }
    return lines
  }

  function arrange(lines: Line[], split: boolean, ignoreWhitespace: boolean) {
    const rows: Row[] = []
    let added = 0, removed = 0
    for (let i = 0; i < lines.length;) {
      const line = lines[i]
      if (line.kind === 'context' || line.kind === 'hunk') {
        rows.push(split && line.kind === 'context' ? {left:line,right:line} : {wide:line})
        i++
        continue
      }
      const old: Line[] = [], next: Line[] = []
      while (lines[i]?.kind === 'remove') old.push(lines[i++])
      while (lines[i]?.kind === 'add') next.push(lines[i++])
      const same = ignoreWhitespace && old.length === next.length &&
        old.every((item,j) => item.code.replace(/\s/g,'') === next[j].code.replace(/\s/g,''))
      if (same) {
        for (let j = 0; j < old.length; j++) {
          const context: Line = {...next[j], old:old[j].old, kind:'context'}
          rows.push(split ? {left:context,right:context} : {wide:context})
        }
      } else {
        added += next.length
        removed += old.length
        if (split) {
          for (let j = 0; j < Math.max(old.length,next.length); j++) rows.push({left:old[j],right:next[j]})
        } else {
          for (const wide of old) rows.push({wide})
          for (const wide of next) rows.push({wide})
        }
      }
    }
    return {added,removed,rows}
  }
</script>

<script lang="ts">
  import { Check, ChevronDown, ChevronRight, Copy, Ellipsis, FileCode2 } from 'lucide-svelte'
  import { onDestroy, untrack } from 'svelte'
  import { call } from './bridge'
  import { clipboardPath } from './editor.svelte'
  import { reason } from './session'
  import type { highlight } from './timeline/highlight'

  let { cwd, threadId, target, version, label, open, toggle, inspect, report, fileMenu, notify,
    split, wrap, ignoreWhitespace, fileKey }: {
    cwd: string
    threadId: string
    target: { mode:'turn'|'live'|'branch'|'commit'|'staged'|'unstaged'; path:string; id?:number }
    version: number
    label: string
    open: boolean
    toggle: () => void
    inspect: (index?: number, revision?: string) => void
    report: (added: number, removed: number) => void
    fileMenu: (anchor: HTMLElement) => void
    notify: (text:string) => void
    split: boolean
    wrap: boolean
    ignoreWhitespace: boolean
    fileKey: string
  } = $props()

  let near = $state(typeof IntersectionObserver === 'undefined')
  function observe(node: HTMLElement) {
    if (typeof IntersectionObserver === 'undefined') return
    const observer = new IntersectionObserver(entries => {
      near = entries.some(e => e.isIntersecting)
    }, {rootMargin:'600px'})
    observer.observe(node)
    return () => observer.disconnect()
  }
  let loaded = -1
  let revision = $state<string>()
  let retry = $state(0)
  let error = $state('')
  let lines = $state.raw<Line[]>()
  let tokens = $state.raw<Awaited<ReturnType<typeof highlight>>>()
  let limit = $state(500)
  const data = $derived(lines && arrange(lines,split,ignoreWhitespace))
  $effect(() => {
    if (data) {
      const {added, removed} = data
      untrack(() => report(added,removed))
    }
  })
  $effect(() => {
    const current = version
    retry
    if (!open || !near || loaded === current) return
    let cancelled = false
    const params = untrack(() => ({cwd,threadId,...target}))
    error = ''
    void call<{text:string; revision?:string}>('git','diff',params).then(async result => {
      if (cancelled) return
      const parsed = parsePatch(result.text)
      tokens = undefined
      revision = result.revision
      lines = parsed
      loaded = current
      if (result.text.length > 12000) return
      const source = result.text.split(/\r?\n/).map(line=>line.slice(1)).join('\n')
      const language = params.path.split('.').pop()?.toLowerCase() ?? ''
      const syntax = await import('./timeline/highlight')
        .then(module => module.highlight(language,source)).catch(() => undefined)
      if (!cancelled) tokens = syntax
    }).catch(e => {
      if (!cancelled) {
        error = reason(e)
        lines = undefined
        report(0,0)
      }
    })
    return () => { cancelled = true }
  })
  let copied = $state(false)
  let timer: ReturnType<typeof setTimeout>
  onDestroy(() => clearTimeout(timer))
  async function copy() {
    try {
      await navigator.clipboard.writeText(clipboardPath(target.path,cwd))
      copied = true
      clearTimeout(timer)
      timer = setTimeout(() => copied = false, 1500)
    } catch (e) { notify(reason(e)) }
  }
</script>

{#snippet cell(line: Line | undefined, side: 'left'|'right'|'both')}
  {#if line}
    <div class={['cell',line.kind,{wide:side==='both'}]}>
      {#if line.kind !== 'hunk'}
        <button class="num" title="Add comment" aria-label={'Comment on line '+(line.next ?? '−'+line.old)}
          onclick={()=>inspect(line.index,revision)}>
          {#if side !== 'right'}<span>{line.old ?? ''}</span>{/if}
          {#if side !== 'left'}<span>{line.next ?? ''}</span>{/if}
        </button>
        <span class="sign">{line.kind==='add'?'+':line.kind==='remove'?'-':' '}</span>
      {/if}
      <span class="content">{#if tokens?.[line.index]}{#each tokens[line.index] as token}<span style:color={`light-dark(${token.variants.light.color},${token.variants.dark.color})`}>{token.content}</span>{/each}{:else}{line.code || ' '}{/if}</span>
    </div>
  {:else}
    <div class="blank"></div>
  {/if}
{/snippet}

<section class="patch" data-key={fileKey} aria-label={target.path} {@attach observe}>
  <div class="bar">
    <button class="fold" title={target.path} aria-expanded={open} aria-label={(open?'Collapse ':'Expand ')+target.path} onclick={toggle}>
      {#if open}<ChevronDown size={16}/>{:else}<ChevronRight size={16}/>{/if}
    </button>
    <button class="path" title="Open preview" onclick={()=>inspect()} oncontextmenu={e=>{e.preventDefault();fileMenu(e.currentTarget)}}>
      <FileCode2 size={14}/><span dir="ltr" class="z-clip">{target.path}</span>
    </button>
    <button class="copy" title={copied?'Copied':'Copy path'} aria-label={copied?'Copied':'Copy file path'} onclick={copy}>
      {#if copied}<Check size={12}/>{:else}<Copy size={12}/>{/if}
    </button>
    <small>{label}</small>
    {#if data && (data.added || data.removed)}
      <span class="plus">+{data.added}</span><span class="minus">−{data.removed}</span>
    {/if}
    <button aria-label={'File actions for '+target.path} aria-haspopup="menu" onclick={e=>fileMenu(e.currentTarget)}><Ellipsis size={14}/></button>
  </div>
  {#if open}
    {#if error}
      <p class="z-danger">{error} <button onclick={()=>retry++}>Retry</button></p>
    {:else if data}
      {#if data.added || data.removed}
        <div class={['code',{split,wrap}]}>
          {#each data.rows.slice(0,limit) as row}
            {#if row.wide}
              {@render cell(row.wide,'both')}
            {:else}
              {@render cell(row.left,'left')}
              {@render cell(row.right,'right')}
            {/if}
          {/each}
        </div>
        {#if data.rows.length > limit}<button class="more" onclick={()=>limit+=500}>Show more</button>{/if}
      {:else}
        <p>{lines?.length?'No net changes in this selection.':'No patch available for this selection.'}</p>
      {/if}
    {:else}
      <div role="status" aria-label="Loading changes..." class="loading"></div>
    {/if}
  {/if}
</section>

<style>
  .patch {min-width:0; border-bottom:1px solid var(--line)}
  .bar {display:flex; align-items:center; gap:6px; height:32px; padding:0 8px; position:sticky; top:0; z-index:1; background:var(--panel); font-size:12px}
  .bar button {display:inline-flex; align-items:center; justify-content:center; border-radius:4px; padding:3px; color:var(--muted)}
  .bar button:hover {color:var(--text); background:var(--hover)}
  .bar .path {min-width:0; gap:6px; color:var(--text); font-weight:500; padding-inline:0}
  .path :global(svg) {flex:none}
  .path span {direction:rtl; text-align:left; unicode-bidi:plaintext}
  .copy {opacity:0}
  .bar:is(:hover,:focus-within) .copy {opacity:1}
  small {margin-left:auto; color:var(--muted); font-size:11px; white-space:nowrap}
  p,.more {padding:8px 12px; margin:0; color:var(--muted); font-size:12px}
  p button,.more {text-decoration:underline}
  .code {display:grid; grid-template-columns:minmax(100%,max-content); font:12px/20px var(--font-mono,ui-monospace,Consolas,monospace); overflow-x:auto; white-space:pre; tab-size:2; user-select:text}
  .code.split {grid-template-columns:repeat(2,minmax(max-content,1fr)); min-width:100%}
  .code.wrap {grid-template-columns:minmax(0,1fr); white-space:pre-wrap; overflow-wrap:anywhere}
  .code.wrap.split {grid-template-columns:repeat(2,minmax(0,1fr))}
  .cell {display:flex; min-width:max-content; padding-right:8px}
  .wrap .cell {min-width:0}
  .wide {grid-column:1/-1}
  .num {align-self:stretch; display:flex; justify-content:end; flex-shrink:0; color:var(--muted); user-select:none; font:inherit; font-size:11px; padding-inline:4px; background:#8881}
  .num span {width:3.3em; text-align:right}
  .num:hover {background:var(--accent); color:var(--bg)}
  .sign {flex:none; width:1.6em; text-align:center; user-select:none}
  .add {background:light-dark(#dafbe1,#23863633)}
  .remove {background:light-dark(#ffebe9,#da363333)}
  .add .num:not(:hover) {background:#2da44e24}
  .remove .num:not(:hover) {background:#cf222e20}
  .hunk,.blank {background:var(--hover); color:var(--muted); padding-left:8px}
  .hunk {font-size:11px; line-height:24px}
  .plus,.minus {font-size:11px; font-variant-numeric:tabular-nums}
  .add .sign,.plus {color:light-dark(#1a7f37,#3fb950)}
  .remove .sign,.minus {color:light-dark(#cf222e,#f85149)}
  .loading {margin:12px; height:40px; background:repeating-linear-gradient(var(--hover) 0 10px,transparent 10px 18px); width:60%}
</style>
