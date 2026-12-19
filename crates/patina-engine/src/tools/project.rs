//! A tune project's versions and variants (`crate::project`).

use super::{Tier, Tool};

pub(super) static TOOLS: &[Tool] = &[
    Tool {
        name: "list_versions",
        title: "List a project's versions",
        tier: Tier::Observe,
        description: "A tune project's saved versions on its current variant (newest first), its variants, what was flashed, and how the session's draft differs from the latest version. Reads the project only.",
        schema: crate::project::schema_project,
        run: |e, _, a| crate::project::list_versions(e, a),
    },
    Tool {
        name: "save_version",
        title: "Save a version",
        tier: Tier::Draft,
        description: "Save the session's draft of a tune project's tables, with the session's history, as a new version of the project (its git repository), with rationale as the message. Nothing is saved when the draft is the latest version. Writes the project only; touches no vehicle.",
        schema: crate::project::schema_save,
        run: |e, _, a| crate::project::save_version(e, a),
    },
    Tool {
        name: "restore_version",
        title: "Restore a version",
        tier: Tier::Draft,
        description: "Bring a saved version's table values into the session's draft, one change per table that differs (each undoable with undo_change); the project's tables are loaded into the session first when they are not there. Saves nothing.",
        schema: crate::project::schema_restore,
        run: crate::project::restore_version,
    },
    Tool {
        name: "create_variant",
        title: "Create a variant",
        tier: Tier::Draft,
        description: "Start a variant of a tune project (a branch of its versions, e.g. a race fuel tune beside the street one) from its current version, and make it the project's variant. Writes the project only.",
        schema: crate::project::schema_create_variant,
        run: |e, _, a| crate::project::create_variant(e, a),
    },
    Tool {
        name: "switch_variant",
        title: "Switch variants",
        tier: Tier::Draft,
        description: "Make another variant the project's and bring its latest version into the session's draft (one change per table that differs). Refused while the draft has unsaved changes. Writes the project only.",
        schema: crate::project::schema_switch_variant,
        run: crate::project::switch_variant,
    },
];
