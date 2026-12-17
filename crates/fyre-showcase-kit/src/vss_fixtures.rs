//! Authentic VSS 1.1.0 stylesheets for the Fyre Rune showcase:
//! - `/styles/tokens.vss` (`text/vss`, dialect-agnostic shared design tokens)
//! - `/styles/rune.vss` (`text/rune+vss`, Rune fluent modifiers + `@import` + `@layer` + `@media`
//!   + `@supports` signature probe + `&` nesting + `var()` + `attr()` + `reset;`)

/// Shared dialect-agnostic design tokens (`text/vss`, `SPEC.md` §7.3).
pub const TOKENS_VSS: &str = r#"/* Fyre Shared Design Tokens (text/vss) */
:root {
    --surface-canvas: #0b1020;
    --surface-card: #131b2e;
    --surface-elevated: #1e293b;
    --border-subtle: #334155;
    --text-primary: #f8fafc;
    --text-muted: #94a3b8;
    --accent-brand: #ff5a1f;
    --accent-sky: #38bdf8;
    --accent-code: #38bdf8;
    --accent-emerald: #10b981;
    --accent-amber: #f59e0b;
    --radius-card: 12;
    --space-card: 16;
}

@media (prefers-color-scheme: light) {
    :root {
        --surface-canvas: #f8fafc;
        --surface-card: #ffffff;
        --surface-elevated: #f1f5f9;
        --border-subtle: #cbd5e1;
        --text-primary: #0f172a;
        --text-muted: #475569;
        --accent-brand: #c2410c;
        --accent-sky: #0369a1;
        --accent-code: #0369a1;
        --accent-emerald: #047857;
    }
}
"#;

/// Rune dialect stylesheet (`text/rune+vss`) exercising `@import`, `@layer`, `@media`,
/// `@supports` (real lock-free signature probe), `&` nesting, `var()`, `attr()`, and `reset;`.
pub const RUNE_VSS: &str = r#"/* Fyre Rune Dialect Stylesheet (text/rune+vss) */
@layer tokens, base, components, utilities;
@import url("/styles/tokens.vss") layer(tokens);

@layer base {
    .page {
        .gap(16);
        .padding(20);
        .width(full);
    }

    .muted {
        .foregroundStyle(var(--text-muted));
        .fontSize(13);
    }
}

@layer components {
    .hero-card {
        .gap(10);
        .padding(var(--space-card));
        .background(var(--surface-card));
        .border(1, var(--border-subtle));
        .cornerRadius(var(--radius-card));
        .shadow(md);

        & .hero-title {
            .fontSize(22);
            .fontWeight(bold);
            .foregroundStyle(var(--text-primary));
        }

        & .hero-badge {
            .background(var(--accent-brand));
            .foregroundStyle(#ffffff);
            .px(10);
            .py(3);
            .cornerRadius(full);
        }
    }

    .metric-card {
        .gap(6);
        .padding(14);
        .background(var(--surface-elevated));
        .border(1, var(--border-subtle));
        .cornerRadius(10);
    }

    .vss-attr-demo {
        .padding(12);
        .cornerRadius(10);
        .border(2, attr(data-accent type(<color>), #38bdf8));
        .background(var(--surface-elevated));
    }

    .vss-reset-demo {
        .background(#ef4444);
        .padding(24);
        reset;
        .padding(12);
        .background(var(--surface-elevated));
        .border(1, var(--accent-emerald));
        .cornerRadius(8);
    }
}

@supports (shadow(md)) {
    .supports-probe-box {
        .shadow(md);
        .border(2, var(--accent-emerald));
        .padding(12);
        .cornerRadius(10);
        .background(var(--surface-elevated));
    }
}

@supports (nonExistentFutureModifier(42)) {
    .supports-probe-box {
        .background(#ef4444);
    }
}

@media (prefers-color-scheme: dark) {
    .media-scheme-card {
        .borderColor(var(--accent-sky));
    }
}

@media (prefers-color-scheme: light) {
    .media-scheme-card {
        .borderColor(var(--accent-brand));
    }
}
"#;
