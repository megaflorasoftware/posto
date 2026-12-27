//! Keeps the toolbars that frameworks add to pages in development out of the
//! preview.
//!
//! Hardly any framework can be told so when its server starts, other than in
//! the site's own files or in settings that count for all of the user's sites.
//! Those aren't Posto's to change. So this is done to the server that Posto
//! starts ([`ENVIRONMENT`]) and to what goes through the preview proxy (the
//! rest). A server that the user starts is as it was.
//!
//! What a framework shows about errors stays, since that's of use.

/// Turns off what can be turned off for one server.
pub(crate) const ENVIRONMENT: &[(&str, &str)] = &[
    // SvelteKit's, and that of any site with Svelte's plugin for Vite.
    ("SVELTE_INSPECTOR_OPTIONS", "false"),
];

/// How the paths of scripts end that do nothing but add a toolbar.
const SCRIPTS: &[&str] = &[
    "/astro/runtime/client/dev-toolbar/entrypoint.js",
    // The same, for versions of Astro that name the file.
    "/astro/dist/runtime/client/dev-toolbar/entrypoint.js",
    "/virtual:vue-devtools-path:overlay.js",
    // Vite's own.
    "/__devtools/embedded.js",
];

/// What the proxy answers for those.
pub(crate) const NO_SCRIPT: &[u8] = b"HTTP/1.1 200 OK\r\n\
    Content-Type: text/javascript\r\n\
    Content-Length: 10\r\n\
    Cache-Control: no-store\r\n\
    Connection: close\r\n\r\n\
    export {};";

/// Whether a request, by its path without a query, is for a toolbar.
pub(crate) fn is_toolbar(path: &str) -> bool {
    SCRIPTS.iter().any(|script| path.ends_with(script))
}

/// For the top of every page, before its own scripts. Toolbars that are part of
/// a page's code can only be hidden.
///
/// The styles aren't an element, which a framework that takes over the whole
/// document could trip over or remove.
pub(crate) const HIDE: &str = concat!(
    "<script>(()=>{",
    // It's also how Nuxt's is turned off.
    "if(window.__NUXT_DEVTOOLS_DISABLE__)return;",
    "window.__NUXT_DEVTOOLS_DISABLE__=true;",
    "const hide=(root,css)=>{try{const s=new CSSStyleSheet();s.replaceSync(css);",
    "root.adoptedStyleSheets=[...root.adoptedStyleSheets,s]}catch(e){",
    "const s=document.createElement('style');s.textContent=css;(root.head||root).append(s)}};",
    "hide(document,'",
    // Next.js up to version 14, while it builds.
    "#__next-build-watcher,",
    // SolidStart. What's beside it shows errors.
    "[data-start-dev-toolbar]>[tc-toolbar],",
    // TanStack's, of which the last two can be there by themselves.
    "[data-testid=tanstack_devtools],.TanStackRouterDevtools,.tsqd-transitions-container,",
    "#react_router_devtools",
    "{display:none!important}');",
    // Next.js has its button in a shadow root, with the errors.
    "const attach=Element.prototype.attachShadow;",
    "Element.prototype.attachShadow=function(o){const root=attach.call(this,o);",
    "if(this.localName==='nextjs-portal')hide(root,'",
    "[data-next-mark],[data-nextjs-dev-tools-button]{display:none!important}",
    "#devtools-indicator:not(:has([data-issues])){display:none!important}');",
    "return root}",
    "})()</script>"
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbars_are_told_from_the_sites_own_scripts() {
        for path in [
            "/@id/astro/runtime/client/dev-toolbar/entrypoint.js",
            "/docs/@id/astro/runtime/client/dev-toolbar/entrypoint.js",
            "/node_modules/astro/dist/runtime/client/dev-toolbar/entrypoint.js",
            "/@id/virtual:vue-devtools-path:overlay.js",
            "/__devtools/embedded.js",
        ] {
            assert!(is_toolbar(path), "{path}");
        }
        for path in ["/", "/@vite/client", "/src/dev-toolbar/entrypoint.js"] {
            assert!(!is_toolbar(path), "{path}");
        }
    }

    #[test]
    fn the_empty_script_is_as_long_as_it_says() {
        let answer = std::str::from_utf8(NO_SCRIPT).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        assert!(head.contains(&format!("Content-Length: {}\r\n", body.len())));
    }
}
