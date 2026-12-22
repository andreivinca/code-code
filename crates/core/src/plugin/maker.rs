//! Projects made from a form: what the user types says what the project is.

use std::path::{Path, PathBuf};

use super::view::{Form, FormValues, PluginFuture};

/// Makes the projects of a plugin that are not files or folders the user picks, and
/// changes them later with the same form.
pub trait ProjectMaker {
    /// The fields of its "Add" dialog; [`Self::create`] makes the project of what was typed.
    fn creation_form(&self) -> Form;

    /// Try what was typed in the creation form; the answer says what was found.
    fn test_form(&self, values: &FormValues) -> PluginFuture<String> {
        let _ = values;
        Box::pin(async { anyhow::bail!("This kind of project cannot be tried first") })
    }

    /// Make the project the creation form describes, and say where it is, to open it.
    fn create(&self, values: &FormValues) -> anyhow::Result<PathBuf>;

    /// The form that changes the project at `path`, filled in with what it was made from;
    /// [`Self::edit`] takes its values.
    fn edit_form(&self, path: &Path) -> anyhow::Result<Form>;

    /// Change the project at `path` to what its edit form describes.
    fn edit(&self, path: &Path, values: &FormValues) -> anyhow::Result<()>;
}
