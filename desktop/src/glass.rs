//! Blurs the desktop behind a floating card. Page CSS can only blur its own content.
use tauri::WebviewWindow;

/// The card's inset and corner radius in notice.css, answer.css and settings.css.
const INSET: f64 = 12.;
const RADIUS: f64 = 21.;

/// Best effort. Without it the card is still tinted enough to read.
pub fn apply(window: &WebviewWindow) {
    let target = window.clone();
    let _ = window.run_on_main_thread(move || {
        let _ = platform::apply(&target);
    });
}

#[cfg(windows)]
mod platform {
    use super::{INSET, RADIUS};
    use anyhow::Result;
    use std::{sync::Mutex, time::Duration};
    use tauri::{PhysicalSize, WebviewWindow, WindowEvent};
    use windows::{
        System::DispatcherQueue,
        UI::Composition::{Compositor, RectangleClip},
        Win32::{
            Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute},
            System::WinRT::{
                Composition::ICompositorDesktopInterop, CreateDispatcherQueueController,
                DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions,
            },
        },
        core::{Interface, h},
    };
    use windows_numerics::Vector2;

    pub fn apply(window: &WebviewWindow) -> Result<()> {
        let hwnd = window.hwnd()?;
        let enabled = 1_i32;
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_HOSTBACKDROPBRUSH,
                (&raw const enabled).cast(),
                size_of_val(&enabled) as u32,
            )?;
            if DispatcherQueue::GetForCurrentThread().is_err() {
                // The compositor commits through this queue for the life of the UI thread.
                std::mem::forget(CreateDispatcherQueueController(DispatcherQueueOptions {
                    dwSize: size_of::<DispatcherQueueOptions>() as u32,
                    threadType: DQTYPE_THREAD_CURRENT,
                    apartmentType: DQTAT_COM_NONE,
                })?);
            }
        }
        let compositor = Compositor::new()?;
        let target = unsafe {
            compositor
                .cast::<ICompositorDesktopInterop>()?
                .CreateDesktopWindowTarget(hwnd, false)?
        };
        let blur = compositor.CreateSpriteVisual()?;
        let clip = compositor.CreateRectangleClip()?;
        blur.SetRelativeSizeAdjustment(Vector2::one())?;
        blur.SetBrush(&compositor.CreateHostBackdropBrush()?)?;
        blur.SetClip(&clip)?;
        target.SetRoot(&blur)?;
        let size = window.inner_size()?;
        fit(&clip, size, size, window.scale_factor()?)?;
        let handle = window.clone();
        let current = Mutex::new(size);
        window.on_window_event(move |event| {
            let _keep = &target;
            if let WindowEvent::Resized(size) = event {
                let old = std::mem::replace(&mut *current.lock().unwrap(), *size);
                let _ = fit(&clip, old, *size, handle.scale_factor().unwrap_or(1.));
            }
        });
        Ok(())
    }

    fn fit(
        clip: &RectangleClip,
        old: PhysicalSize<u32>,
        new: PhysicalSize<u32>,
        scale: f64,
    ) -> Result<()> {
        let [inset, radius] = [INSET, RADIUS].map(|v| (v * scale) as f32);
        let corner = Vector2::new(radius, radius);
        clip.SetLeft(inset)?;
        clip.SetTop(inset)?;
        clip.SetTopLeftRadius(corner)?;
        clip.SetTopRightRadius(corner)?;
        clip.SetBottomLeftRadius(corner)?;
        clip.SetBottomRightRadius(corner)?;
        for (edge, old, new) in [
            (h!("Right"), old.width, new.width),
            (h!("Bottom"), old.height, new.height),
        ] {
            // The page repaints a few frames after the window grows. Bare blur must not get ahead of it.
            let ease = if new > old { 80 } else { 1 };
            let motion = clip.Compositor()?.CreateScalarKeyFrameAnimation()?;
            motion.InsertKeyFrame(1., new as f32 - inset)?;
            motion.SetDuration(Duration::from_millis(ease).into())?;
            clip.StartAnimation(edge, &motion)?;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{INSET, RADIUS};
    use anyhow::{Context, Result};
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSAppearance, NSAppearanceCustomization, NSAppearanceNameVibrantDark,
        NSAutoresizingMaskOptions, NSView, NSVisualEffectMaterial, NSVisualEffectState,
        NSVisualEffectView, NSWindowOrderingMode,
    };
    use tauri::WebviewWindow;

    pub fn apply(window: &WebviewWindow) -> Result<()> {
        let thread = MainThreadMarker::new().context("Not on the main thread")?;
        // The window owns its content view for at least as long as this call.
        let content = unsafe { window.ns_view()?.cast::<NSView>().as_ref() }.context("No view")?;
        let mut frame = content.bounds();
        frame.origin.x += INSET;
        frame.origin.y += INSET;
        frame.size.width -= 2. * INSET;
        frame.size.height -= 2. * INSET;
        let blur = NSVisualEffectView::initWithFrame(thread.alloc(), frame);
        blur.setAutoresizingMask(
            NSAutoresizingMaskOptions::ViewWidthSizable
                | NSAutoresizingMaskOptions::ViewHeightSizable,
        );
        blur.setMaterial(NSVisualEffectMaterial::HUDWindow);
        // These windows rarely have focus, and the default state turns solid without it.
        blur.setState(NSVisualEffectState::Active);
        blur.setAppearance(
            NSAppearance::appearanceNamed(unsafe { NSAppearanceNameVibrantDark }).as_deref(),
        );
        blur.setWantsLayer(true);
        if let Some(layer) = blur.layer() {
            layer.setCornerRadius(RADIUS);
            layer.setMasksToBounds(true);
        }
        content.addSubview_positioned_relativeTo(&blur, NSWindowOrderingMode::Below, None);
        Ok(())
    }
}
