//! Glue between blocking `atlas-core` calls and GPUI views.

use gpui::Context;

/// Runs `job` on the background thread pool and then hands its result to `done` on the main
/// thread, with mutable access to the view. If the view was closed meanwhile the result is dropped.
pub fn run_async<V, T>(
    cx: &mut Context<V>,
    job: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&mut V, T, &mut Context<V>) + 'static,
) where
    V: 'static,
    T: Send + 'static,
{
    let task = cx.background_executor().spawn(async move { job() });
    cx.spawn(async move |this, cx| {
        let value = task.await;
        this.update(cx, |this, cx| done(this, value, cx)).ok();
    })
    .detach();
}
