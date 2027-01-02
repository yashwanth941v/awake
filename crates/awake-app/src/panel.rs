use crate::model::AwakeModel;
use awake_core::monotonic_secs;
use awake_core::policy::{DisplayPolicy, DurationChoice, Power};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Sel};
use objc2::{
    AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAnimationContext, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSBezelStyle, NSBox,
    NSBoxType, NSButton, NSCellImagePosition, NSColor, NSControlSize, NSEvent, NSFont,
    NSFontAttributeName, NSFontWeightMedium, NSFontWeightSemibold, NSForegroundColorAttributeName,
    NSImage, NSImageCacheMode, NSImageSymbolConfiguration, NSImageView, NSLayoutAttribute,
    NSLayoutConstraintOrientation, NSLayoutPriorityDefaultLow, NSLayoutPriorityRequired,
    NSPopUpButton, NSProgressIndicator, NSProgressIndicatorStyle, NSSegmentDistribution,
    NSSegmentSwitchTracking, NSSegmentedControl, NSStackView, NSTextField,
    NSUserInterfaceLayoutOrientation, NSView, NSViewController, NSWorkspace,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{NSAttributedString, NSDictionary, NSEdgeInsets, NSString};
use std::cell::{Cell, RefCell};
use std::ptr::NonNull;

pub const PANEL_WIDTH: f64 = 308.0;
const DISCLOSURE_DURATION: f64 = 0.34;
const SWITCH_DURATION: f64 = 0.16;
const FEEDBACK_FADE_DURATION: f64 = 0.18;
const SEGMENT_FADE_DURATION: f64 = 0.21;

pub fn awake_orange() -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(1.0, 105.0 / 255.0, 18.0 / 255.0, 1.0)
}

pub fn reduce_motion_enabled() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Native-geometry macOS mini toggle switch (`26x15pt`) with Awake's `#FF6912`
/// orange accent, knob drop shadow, subtle press-state widen, and 0.16s slide animation.
pub(crate) struct SwitchIvars {
    on: Cell<bool>,
    pressed: Cell<bool>,
    enabled: Cell<bool>,
    use_orange: Cell<bool>,
    track: Retained<NSBox>,
    knob: Retained<NSBox>,
    target: Cell<usize>,
    action: Cell<Option<Sel>>,
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SwitchIvars]
    pub(crate) struct AwakeSwitch;

    impl AwakeSwitch {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, _event: &NSEvent) {
            if !self.ivars().enabled.get() {
                return;
            }
            self.ivars().pressed.set(true);
            self.update_visuals(true);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _event: &NSEvent) {
            if !self.ivars().enabled.get() || !self.ivars().pressed.get() {
                return;
            }
            self.ivars().pressed.set(false);
            let next = !self.ivars().on.get();
            self.ivars().on.set(next);
            self.update_visuals(true);
            let target_ptr = self.ivars().target.get();
            if let Some(action) = self.ivars().action.get() {
                if target_ptr != 0 {
                    unsafe {
                        let target = &*(target_ptr as *const AnyObject);
                        let _: () = msg_send![target, performSelector: action, withObject: self];
                    }
                }
            }
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }
    }
);

impl AwakeSwitch {
    pub fn new(mtm: MainThreadMarker, target: &AnyObject, action: Sel) -> Retained<Self> {
        let track = NSBox::new(mtm);
        track.setBoxType(NSBoxType::Custom);
        track.setBorderWidth(0.0);
        track.setCornerRadius(7.5);
        track.setFrame(CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(26.0, 15.0)));

        let knob = NSBox::new(mtm);
        knob.setBoxType(NSBoxType::Custom);
        knob.setBorderWidth(0.0);
        knob.setCornerRadius(6.0);
        knob.setFillColor(&NSColor::whiteColor());
        knob.setFrame(CGRect::new(CGPoint::new(1.5, 1.5), CGSize::new(12.0, 12.0)));
        knob.setWantsLayer(true);
        unsafe {
            let layer: *mut AnyObject = msg_send![&*knob, layer];
            if !layer.is_null() {
                let _: () = msg_send![layer, setShadowOpacity: 0.22f32];
                let _: () = msg_send![layer, setShadowRadius: 1.2f64];
                let _: () = msg_send![layer, setShadowOffset: CGSize::new(0.0, -0.5)];
            }
        }

        let ivars = SwitchIvars {
            on: Cell::new(false),
            pressed: Cell::new(false),
            enabled: Cell::new(true),
            use_orange: Cell::new(true),
            track,
            knob,
            target: Cell::new(target as *const AnyObject as usize),
            action: Cell::new(Some(action)),
        };
        let this = Self::alloc(mtm).set_ivars(ivars);
        let view: Retained<Self> = unsafe {
            msg_send![super(this), initWithFrame: CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(26.0, 15.0))]
        };
        view.setTranslatesAutoresizingMaskIntoConstraints(false);
        view.widthAnchor().constraintEqualToConstant(26.0).setActive(true);
        view.heightAnchor().constraintEqualToConstant(15.0).setActive(true);
        view.addSubview(&view.ivars().track);
        view.ivars().track.addSubview(&view.ivars().knob);
        view.update_visuals(false);
        view
    }

    pub fn is_on(&self) -> bool {
        self.ivars().on.get()
    }

    pub fn set_on(&self, on: bool, animated: bool) {
        if self.ivars().on.get() == on {
            return;
        }
        self.ivars().on.set(on);
        self.update_visuals(animated);
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.ivars().enabled.set(enabled);
        self.setAlphaValue(if enabled { 1.0 } else { 0.55 });
    }

    pub fn set_use_orange(&self, use_orange: bool) {
        if self.ivars().use_orange.get() != use_orange {
            self.ivars().use_orange.set(use_orange);
            self.update_visuals(false);
        }
    }

    fn update_visuals(&self, animated: bool) {
        let on = self.ivars().on.get();
        let pressed = self.ivars().pressed.get();
        let fill = if on {
            if self.ivars().use_orange.get() {
                awake_orange()
            } else {
                NSColor::controlAccentColor()
            }
        } else {
            NSColor::tertiaryLabelColor()
        };
        let knob_w = if pressed { 14.5 } else { 12.0 };
        let knob_x = if on { 26.0 - 1.5 - knob_w } else { 1.5 };
        let knob_frame = CGRect::new(CGPoint::new(knob_x, 1.5), CGSize::new(knob_w, 12.0));

        if animated && !reduce_motion_enabled() {
            let track = self.ivars().track.clone();
            let knob = self.ivars().knob.clone();
            let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
                let ctx = unsafe { ctx.as_ref() };
                ctx.setDuration(SWITCH_DURATION);
                ctx.setAllowsImplicitAnimation(true);
                track.setFillColor(&fill);
                unsafe {
                    let animator: Retained<NSView> = msg_send![&*knob, animator];
                    animator.setFrame(knob_frame);
                }
            });
            NSAnimationContext::runAnimationGroup_completionHandler(&block, None);
        } else {
            self.ivars().track.setFillColor(&fill);
            self.ivars().knob.setFrame(knob_frame);
        }
    }
}

/// Renders a single duration segment's label image with smooth emphasis interpolation
/// (alpha `0.74 -> 1.0`, weight `Medium -> Semibold`), matching `DurationSegments.labelImage`.
fn render_segment_image(choice: DurationChoice, emphasis: f64) -> Retained<NSImage> {
    let alpha = 0.74 + 0.26 * emphasis;
    let medium = unsafe { NSFontWeightMedium };
    let semibold = unsafe { NSFontWeightSemibold };
    let weight = medium + emphasis * (semibold - medium);
    let size = CGSize::new(32.0, 18.0);
    let block = RcBlock::new(move |rect: CGRect| -> objc2::runtime::Bool {
        let label_color = NSColor::labelColor();
        let color = label_color.colorWithAlphaComponent(label_color.alphaComponent() * alpha);
        if choice == DurationChoice::Forever {
            if let Some(sym) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("infinity"),
                None,
            ) {
                let cfg =
                    NSImageSymbolConfiguration::configurationWithPointSize_weight(12.0, weight);
                let sized = sym.imageWithSymbolConfiguration(&cfg).unwrap_or(sym);
                let s = sized.size();
                let pt = CGPoint::new(
                    (rect.origin.x + rect.size.width / 2.0 - s.width / 2.0).round(),
                    (rect.origin.y + rect.size.height / 2.0 - s.height / 2.0).round(),
                );
                // NSCompositingOperationSourceOver = 2, SourceIn = 5
                unsafe {
                    let _: () = msg_send![
                        &*sized,
                        drawAtPoint: pt,
                        fromRect: CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0)),
                        operation: 2usize,
                        fraction: 1.0f64
                    ];
                }
                color.setFill();
                objc2_app_kit::NSRectFillUsingOperation(
                    rect,
                    objc2_app_kit::NSCompositingOperation::SourceIn,
                );
            }
        } else {
            let font = NSFont::systemFontOfSize_weight(13.0, weight);
            let title = NSString::from_str(choice.title());
            let attrs: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
                NSDictionary::from_slices(
                    &[NSFontAttributeName, NSForegroundColorAttributeName],
                    &[
                        (&*font as &NSFont).as_ref(),
                        (&*color as &NSColor).as_ref(),
                    ],
                )
            };
            let attr_str = unsafe {
                NSAttributedString::initWithString_attributes(
                    NSAttributedString::alloc(),
                    &title,
                    Some(&attrs),
                )
            };
            let s: CGSize = unsafe { msg_send![&*attr_str, size] };
            let pt = CGPoint::new(
                (rect.origin.x + rect.size.width / 2.0 - s.width / 2.0).round(),
                (rect.origin.y + rect.size.height / 2.0 - s.height / 2.0).round(),
            );
            unsafe {
                let _: () = msg_send![&*attr_str, drawAtPoint: pt];
            }
        }
        objc2::runtime::Bool::YES
    });

    let img: Retained<NSImage> = unsafe {
        msg_send![
            objc2::runtime::AnyClass::get(c"NSImage").unwrap(),
            imageWithSize: size,
            flipped: false,
            drawingHandler: &*block
        ]
    };
    img.setCacheMode(NSImageCacheMode::Never);
    img.setAccessibilityDescription(Some(&NSString::from_str(choice.tooltip())));
    img
}

fn make_label(
    mtm: MainThreadMarker,
    text: &str,
    font: &NSFont,
    color: &NSColor,
) -> Retained<NSTextField> {
    let label = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    label.setFont(Some(font));
    label.setTextColor(Some(color));
    label.setTranslatesAutoresizingMaskIntoConstraints(false);
    label
}

fn make_wrapping_note(mtm: MainThreadMarker, text: &str, color: &NSColor) -> Retained<NSTextField> {
    let label = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
    label.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    label.setTextColor(Some(color));
    label.setTranslatesAutoresizingMaskIntoConstraints(false);
    label.setPreferredMaxLayoutWidth(PANEL_WIDTH - 28.0);
    label
}

fn make_separator(mtm: MainThreadMarker) -> Retained<NSBox> {
    let sep = NSBox::new(mtm);
    sep.setBoxType(NSBoxType::Separator);
    sep.setTranslatesAutoresizingMaskIntoConstraints(false);
    sep
}

fn make_symbol_view(mtm: MainThreadMarker, name: &str, width: f64) -> Retained<NSImageView> {
    let iv = NSImageView::new(mtm);
    iv.setTranslatesAutoresizingMaskIntoConstraints(false);
    if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str(name),
        None,
    ) {
        iv.setImage(Some(&img));
    }
    iv.setContentTintColor(Some(&NSColor::secondaryLabelColor()));
    iv.widthAnchor().constraintEqualToConstant(width).setActive(true);
    iv
}

fn set_capsule_shape(obj: &AnyObject) {
    unsafe {
        let responds: bool = msg_send![obj, respondsToSelector: sel!(setBorderShape:)];
        if responds {
            let _: () = msg_send![obj, setBorderShape: 2isize];
        }
    }
}

fn set_tabs_role(obj: &AnyObject) {
    unsafe {
        let responds: bool = msg_send![obj, respondsToSelector: sel!(setRole:)];
        if responds {
            let _: () = msg_send![obj, setRole: 1isize];
        }
    }
}

fn make_hstack(mtm: MainThreadMarker, spacing: f64) -> Retained<NSStackView> {
    let stack = NSStackView::new(mtm);
    stack.setOrientation(NSUserInterfaceLayoutOrientation::Horizontal);
    stack.setAlignment(NSLayoutAttribute::CenterY);
    stack.setSpacing(spacing);
    stack.setTranslatesAutoresizingMaskIntoConstraints(false);
    stack
}

fn make_vstack(mtm: MainThreadMarker, spacing: f64) -> Retained<NSStackView> {
    let stack = NSStackView::new(mtm);
    stack.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
    stack.setAlignment(NSLayoutAttribute::Leading);
    stack.setSpacing(spacing);
    stack.setTranslatesAutoresizingMaskIntoConstraints(false);
    stack
}

fn make_spacer(mtm: MainThreadMarker) -> Retained<NSView> {
    let v = NSView::new(mtm);
    v.setTranslatesAutoresizingMaskIntoConstraints(false);
    v.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    v.setContentCompressionResistancePriority_forOrientation(
        1.0,
        NSLayoutConstraintOrientation::Horizontal,
    );
    v
}

fn make_dot(mtm: MainThreadMarker) -> Retained<NSBox> {
    let dot = NSBox::new(mtm);
    dot.setBoxType(NSBoxType::Custom);
    dot.setBorderWidth(0.0);
    dot.setCornerRadius(3.0);
    dot.setFillColor(&awake_orange());
    dot.setTranslatesAutoresizingMaskIntoConstraints(false);
    dot.widthAnchor().constraintEqualToConstant(6.0).setActive(true);
    dot.heightAnchor().constraintEqualToConstant(6.0).setActive(true);
    dot
}

fn animate_hidden(view: &NSView, hidden: bool, animated: bool) {
    if view.isHidden() == hidden {
        return;
    }
    if animated && !reduce_motion_enabled() {
        let v = view.retain();
        let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
            let ctx = unsafe { ctx.as_ref() };
            ctx.setDuration(DISCLOSURE_DURATION);
            ctx.setAllowsImplicitAnimation(true);
            unsafe {
                let animator: Retained<NSView> = msg_send![&*v, animator];
                animator.setHidden(hidden);
            }
        });
        NSAnimationContext::runAnimationGroup_completionHandler(&block, None);
    } else {
        view.setHidden(hidden);
    }
}

fn set_layer_scale(view: &NSView, scale: f64) {
    view.setWantsLayer(true);
    unsafe {
        let layer: *mut AnyObject = msg_send![view, layer];
        if !layer.is_null() {
            let key = NSString::from_str("transform.scale");
            let num: Retained<AnyObject> = msg_send![
                objc2::runtime::AnyClass::get(c"NSNumber").unwrap(),
                numberWithDouble: scale
            ];
            let _: () = msg_send![layer, setValue: &*num, forKeyPath: &*key];
        }
    }
}

struct SegmentFadeState {
    emphasis: [f64; 7],
    start: [f64; 7],
    selected: usize,
    began_at: Option<f64>,
}

pub struct PanelViews {
    pub controller: Retained<NSViewController>,
    root_stack: Retained<NSStackView>,

    // Header
    title_label: Retained<NSTextField>,
    startup_spinner: Retained<NSProgressIndicator>,
    subtitle_label: Retained<NSTextField>,
    action_button: Retained<NSButton>,

    // Duration picker
    seg_backdrop: Retained<NSBox>,
    duration_segments: Retained<NSSegmentedControl>,
    seg_fade: RefCell<SegmentFadeState>,

    // Main toggles
    closed_row: Retained<NSStackView>,
    closed_switch: Retained<AwakeSwitch>,
    closed_section: Retained<NSStackView>,
    display_row: Retained<NSStackView>,
    display_switch: Retained<AwakeSwitch>,
    display_note: Retained<NSTextField>,
    last_display_note: RefCell<String>,
    helper_row: Retained<NSStackView>,
    thermal_note: Retained<NSTextField>,
    info_note: Retained<NSTextField>,

    // Settings disclosure
    settings_section: Retained<NSStackView>,
    login_switch: Retained<AwakeSwitch>,
    auto_switch: Retained<AwakeSwitch>,
    cutoff_popup: Retained<NSPopUpButton>,
    hide_switch: Retained<AwakeSwitch>,
    hide_note: Retained<NSTextField>,
    auto_note: Retained<NSTextField>,
    system_accent_switch: Retained<AwakeSwitch>,
    updates_switch: Retained<AwakeSwitch>,

    // Update rows
    update_avail_row: Retained<NSStackView>,
    update_avail_label: Retained<NSTextField>,
    update_avail_dot: Retained<NSBox>,
    update_install_btn: Retained<NSButton>,
    update_avail_subnote: Retained<NSTextField>,

    update_idle_row: Retained<NSStackView>,
    update_idle_label: Retained<NSTextField>,
    last_update_label: RefCell<String>,

    // Footer (morphing gearshape <-> chevron.up)
    settings_btn: Retained<NSButton>,
    gear_container: Retained<NSView>,
    chevron_icon: Retained<NSImageView>,
    footer_update_dot: Retained<NSBox>,
    quit_btn: Retained<NSButton>,

    initialized: Cell<bool>,
    last_show_details: Cell<bool>,
}

impl PanelViews {
    pub fn build(mtm: MainThreadMarker, target: &AnyObject) -> Self {
        let controller = NSViewController::new(mtm);
        let root_view = NSView::initWithFrame(
            NSView::alloc(mtm),
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(PANEL_WIDTH, 240.0)),
        );
        root_view.setTranslatesAutoresizingMaskIntoConstraints(false);

        let root_stack = make_vstack(mtm, 0.0);
        root_stack.setEdgeInsets(NSEdgeInsets {
            top: 0.0,
            left: 14.0,
            bottom: 0.0,
            right: 14.0,
        });
        root_view.addSubview(&root_stack);

        root_stack
            .topAnchor()
            .constraintEqualToAnchor(&root_view.topAnchor())
            .setActive(true);
        root_stack
            .bottomAnchor()
            .constraintEqualToAnchor(&root_view.bottomAnchor())
            .setActive(true);
        root_stack
            .leadingAnchor()
            .constraintEqualToAnchor(&root_view.leadingAnchor())
            .setActive(true);
        root_stack
            .trailingAnchor()
            .constraintEqualToAnchor(&root_view.trailingAnchor())
            .setActive(true);
        root_view
            .widthAnchor()
            .constraintEqualToConstant(PANEL_WIDTH)
            .setActive(true);

        // === HEADER ===
        let header = make_hstack(mtm, 8.0);
        header.setEdgeInsets(NSEdgeInsets {
            top: 11.0,
            left: 0.0,
            bottom: 8.0,
            right: 0.0,
        });

        let title_col = make_vstack(mtm, 3.0);
        let title_row = make_hstack(mtm, 6.0);
        let title_font = NSFont::systemFontOfSize_weight(13.0, unsafe { NSFontWeightSemibold });
        let title_label = make_label(mtm, "Awake", &title_font, &NSColor::labelColor());
        let startup_spinner = NSProgressIndicator::new(mtm);
        startup_spinner.setStyle(NSProgressIndicatorStyle::Spinning);
        startup_spinner.setControlSize(NSControlSize::Mini);
        startup_spinner.setHidden(true);
        startup_spinner.setTranslatesAutoresizingMaskIntoConstraints(false);
        title_row.addArrangedSubview(&title_label);
        title_row.addArrangedSubview(&startup_spinner);

        let subtitle_font = NSFont::systemFontOfSize(12.0);
        let subtitle_label =
            make_label(mtm, "Ready", &subtitle_font, &NSColor::secondaryLabelColor());
        title_col.addArrangedSubview(&title_row);
        title_col.addArrangedSubview(&subtitle_label);

        let action_button = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Start"),
                Some(target),
                Some(sel!(toggleSession:)),
                mtm,
            )
        };
        action_button.setBezelStyle(NSBezelStyle::Push);
        action_button.setControlSize(NSControlSize::Regular);
        action_button.setImagePosition(NSCellImagePosition::ImageLeading);
        action_button.setTranslatesAutoresizingMaskIntoConstraints(false);
        set_capsule_shape(&action_button);
        action_button.setContentHuggingPriority_forOrientation(
            NSLayoutPriorityRequired,
            NSLayoutConstraintOrientation::Horizontal,
        );

        header.addArrangedSubview(&title_col);
        header.addArrangedSubview(&make_spacer(mtm));
        header.addArrangedSubview(&action_button);
        root_stack.addArrangedSubview(&header);
        header
            .widthAnchor()
            .constraintEqualToAnchor_constant(&root_stack.widthAnchor(), -28.0)
            .setActive(true);

        // Divider 1
        let div1 = make_separator(mtm);
        root_stack.addArrangedSubview(&div1);
        div1.widthAnchor()
            .constraintEqualToAnchor_constant(&root_stack.widthAnchor(), -28.0)
            .setActive(true);

        // === DURATION SEGMENTS ===
        let seg_wrap = make_vstack(mtm, 0.0);
        seg_wrap.setEdgeInsets(NSEdgeInsets {
            top: 10.0,
            left: 0.0,
            bottom: 3.0,
            right: 0.0,
        });

        let seg_container = NSView::new(mtm);
        seg_container.setTranslatesAutoresizingMaskIntoConstraints(false);
        seg_container
            .heightAnchor()
            .constraintEqualToConstant(32.0)
            .setActive(true);

        let seg_backdrop = NSBox::new(mtm);
        seg_backdrop.setBoxType(NSBoxType::Custom);
        seg_backdrop.setBorderWidth(0.0);
        seg_backdrop.setCornerRadius(14.0);
        seg_backdrop.setFillColor(&NSColor::colorWithWhite_alpha(1.0, 0.07));
        seg_backdrop.setTranslatesAutoresizingMaskIntoConstraints(false);
        seg_container.addSubview(&seg_backdrop);
        seg_backdrop
            .leadingAnchor()
            .constraintEqualToAnchor(&seg_container.leadingAnchor())
            .setActive(true);
        seg_backdrop
            .trailingAnchor()
            .constraintEqualToAnchor(&seg_container.trailingAnchor())
            .setActive(true);
        seg_backdrop
            .topAnchor()
            .constraintEqualToAnchor_constant(&seg_container.topAnchor(), 2.0)
            .setActive(true);
        seg_backdrop
            .bottomAnchor()
            .constraintEqualToAnchor_constant(&seg_container.bottomAnchor(), -2.0)
            .setActive(true);

        let duration_segments = NSSegmentedControl::new(mtm);
        duration_segments.setSegmentCount(DurationChoice::ALL.len() as isize);
        duration_segments.setTrackingMode(NSSegmentSwitchTracking::SelectOne);
        duration_segments.setControlSize(NSControlSize::Large);
        duration_segments.setFont(Some(&NSFont::systemFontOfSize_weight(13.0, unsafe {
            NSFontWeightMedium
        })));
        duration_segments.setSegmentDistribution(NSSegmentDistribution::FillEqually);
        duration_segments.setContentCompressionResistancePriority_forOrientation(
            NSLayoutPriorityDefaultLow,
            NSLayoutConstraintOrientation::Horizontal,
        );
        duration_segments.setContentHuggingPriority_forOrientation(
            NSLayoutPriorityDefaultLow,
            NSLayoutConstraintOrientation::Horizontal,
        );
        duration_segments.setTranslatesAutoresizingMaskIntoConstraints(false);
        set_capsule_shape(&duration_segments);
        set_tabs_role(&duration_segments);
        unsafe {
            duration_segments.setTarget(Some(target));
            duration_segments.setAction(Some(sel!(durationChanged:)));
        }

        for (i, choice) in DurationChoice::ALL.iter().enumerate() {
            let idx = i as isize;
            let width = if matches!(choice, DurationChoice::Half | DurationChoice::Twelve) {
                43.0
            } else {
                32.0
            };
            duration_segments.setWidth_forSegment(width, idx);
            duration_segments.setLabel_forSegment(&NSString::from_str(""), idx);
            duration_segments
                .setToolTip_forSegment(Some(&NSString::from_str(choice.tooltip())), idx);
        }

        seg_container.addSubview(&duration_segments);
        duration_segments
            .leadingAnchor()
            .constraintEqualToAnchor(&seg_container.leadingAnchor())
            .setActive(true);
        duration_segments
            .trailingAnchor()
            .constraintEqualToAnchor(&seg_container.trailingAnchor())
            .setActive(true);
        duration_segments
            .topAnchor()
            .constraintEqualToAnchor(&seg_container.topAnchor())
            .setActive(true);
        duration_segments
            .bottomAnchor()
            .constraintEqualToAnchor(&seg_container.bottomAnchor())
            .setActive(true);

        seg_wrap.addArrangedSubview(&seg_container);
        seg_container
            .widthAnchor()
            .constraintEqualToAnchor(&seg_wrap.widthAnchor())
            .setActive(true);
        root_stack.addArrangedSubview(&seg_wrap);
        seg_wrap
            .widthAnchor()
            .constraintEqualToAnchor_constant(&root_stack.widthAnchor(), -28.0)
            .setActive(true);

        // === MAIN TOGGLES ===
        let main_section = make_vstack(mtm, 0.0);
        main_section.setEdgeInsets(NSEdgeInsets {
            top: 8.0,
            left: 0.0,
            bottom: 8.0,
            right: 0.0,
        });

        let body_font = NSFont::systemFontOfSize(13.0);

        let closed_row = make_hstack(mtm, 9.0);
        let closed_icon = make_symbol_view(mtm, "laptopcomputer", 19.0);
        let closed_lbl = make_label(
            mtm,
            "Run Mac with lid closed",
            &body_font,
            &NSColor::labelColor(),
        );
        let closed_switch = AwakeSwitch::new(mtm, target, sel!(closedModeToggled:));
        closed_row.addArrangedSubview(&closed_icon);
        closed_row.addArrangedSubview(&closed_lbl);
        closed_row.addArrangedSubview(&make_spacer(mtm));
        closed_row.addArrangedSubview(&closed_switch);
        closed_row
            .heightAnchor()
            .constraintGreaterThanOrEqualToConstant(20.0)
            .setActive(true);
        main_section.addArrangedSubview(&closed_row);
        closed_row
            .widthAnchor()
            .constraintEqualToAnchor(&main_section.widthAnchor())
            .setActive(true);

        let closed_section = make_vstack(mtm, 6.0);
        closed_section.setEdgeInsets(NSEdgeInsets {
            top: 6.0,
            left: 0.0,
            bottom: 0.0,
            right: 0.0,
        });

        let display_row = make_hstack(mtm, 9.0);
        let display_icon = make_symbol_view(mtm, "display", 19.0);
        let display_lbl = make_label(
            mtm,
            "Prevent display sleep",
            &body_font,
            &NSColor::labelColor(),
        );
        let display_switch = AwakeSwitch::new(mtm, target, sel!(keepDisplayToggled:));
        display_row.addArrangedSubview(&display_icon);
        display_row.addArrangedSubview(&display_lbl);
        display_row.addArrangedSubview(&make_spacer(mtm));
        display_row.addArrangedSubview(&display_switch);
        display_row
            .heightAnchor()
            .constraintGreaterThanOrEqualToConstant(20.0)
            .setActive(true);
        closed_section.addArrangedSubview(&display_row);
        display_row
            .widthAnchor()
            .constraintEqualToAnchor(&closed_section.widthAnchor())
            .setActive(true);

        let display_note = make_wrapping_note(
            mtm,
            DisplayPolicy::note(false, false),
            &NSColor::secondaryLabelColor(),
        );
        closed_section.addArrangedSubview(&display_note);

        let helper_row = make_hstack(mtm, 6.0);
        let helper_lbl = make_wrapping_note(
            mtm,
            "Awake needs its helper to run with the lid closed.",
            &NSColor::secondaryLabelColor(),
        );
        helper_lbl.setPreferredMaxLayoutWidth(215.0);
        let retry_btn = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Retry"),
                Some(target),
                Some(sel!(retryHelper:)),
                mtm,
            )
        };
        retry_btn.setControlSize(NSControlSize::Small);
        retry_btn.setBezelStyle(NSBezelStyle::Push);
        retry_btn.setTranslatesAutoresizingMaskIntoConstraints(false);
        helper_row.addArrangedSubview(&helper_lbl);
        helper_row.addArrangedSubview(&make_spacer(mtm));
        helper_row.addArrangedSubview(&retry_btn);
        closed_section.addArrangedSubview(&helper_row);
        helper_row
            .widthAnchor()
            .constraintEqualToAnchor(&closed_section.widthAnchor())
            .setActive(true);

        main_section.addArrangedSubview(&closed_section);
        closed_section
            .widthAnchor()
            .constraintEqualToAnchor(&main_section.widthAnchor())
            .setActive(true);

        let thermal_note = make_wrapping_note(
            mtm,
            "Your Mac needs to cool down.",
            &NSColor::systemOrangeColor(),
        );
        thermal_note.setHidden(true);
        main_section.addArrangedSubview(&thermal_note);

        let info_note = make_wrapping_note(mtm, "", &NSColor::systemOrangeColor());
        info_note.setHidden(true);
        main_section.addArrangedSubview(&info_note);

        root_stack.addArrangedSubview(&main_section);
        main_section
            .widthAnchor()
            .constraintEqualToAnchor_constant(&root_stack.widthAnchor(), -28.0)
            .setActive(true);

        // === COLLAPSIBLE SETTINGS SECTION ===
        let settings_section = make_vstack(mtm, 0.0);
        settings_section.setHidden(true);

        let settings_top_div = make_separator(mtm);
        settings_section.addArrangedSubview(&settings_top_div);
        settings_top_div
            .widthAnchor()
            .constraintEqualToAnchor(&settings_section.widthAnchor())
            .setActive(true);

        let settings_inner = make_vstack(mtm, 6.0);
        settings_inner.setEdgeInsets(NSEdgeInsets {
            top: 8.0,
            left: 0.0,
            bottom: 8.0,
            right: 0.0,
        });

        let add_toggle_row = |parent: &NSStackView,
                              title: &str,
                              action: Sel,
                              tooltip: Option<&str>|
         -> Retained<AwakeSwitch> {
            let row = make_hstack(mtm, 8.0);
            let lbl = make_label(mtm, title, &body_font, &NSColor::labelColor());
            let sw = AwakeSwitch::new(mtm, target, action);
            row.addArrangedSubview(&lbl);
            row.addArrangedSubview(&make_spacer(mtm));
            row.addArrangedSubview(&sw);
            row.heightAnchor()
                .constraintGreaterThanOrEqualToConstant(20.0)
                .setActive(true);
            if let Some(tip) = tooltip {
                row.setToolTip(Some(&NSString::from_str(tip)));
            }
            parent.addArrangedSubview(&row);
            row.widthAnchor()
                .constraintEqualToAnchor(&parent.widthAnchor())
                .setActive(true);
            sw
        };

        let login_switch =
            add_toggle_row(&settings_inner, "Launch at login", sel!(loginToggled:), None);
        let auto_switch = add_toggle_row(
            &settings_inner,
            "Start when plugged in",
            sel!(autoToggled:),
            None,
        );

        let cutoff_row = make_hstack(mtm, 8.0);
        let cutoff_lbl = make_label(
            mtm,
            "Stop when battery reaches",
            &body_font,
            &NSColor::labelColor(),
        );
        let cutoff_popup = NSPopUpButton::new(mtm);
        cutoff_popup.setPullsDown(false);
        cutoff_popup.setControlSize(NSControlSize::Small);
        cutoff_popup.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        cutoff_popup.setTranslatesAutoresizingMaskIntoConstraints(false);
        set_capsule_shape(&cutoff_popup);
        for pct in Power::CUTOFFS {
            cutoff_popup.addItemWithTitle(&NSString::from_str(&format!("{pct}%")));
            if let Some(item) = cutoff_popup.lastItem() {
                item.setTag(pct as isize);
            }
        }
        unsafe {
            cutoff_popup.setTarget(Some(target));
            cutoff_popup.setAction(Some(sel!(cutoffChanged:)));
        }
        cutoff_row.addArrangedSubview(&cutoff_lbl);
        cutoff_row.addArrangedSubview(&make_spacer(mtm));
        cutoff_row.addArrangedSubview(&cutoff_popup);
        settings_inner.addArrangedSubview(&cutoff_row);
        cutoff_row
            .widthAnchor()
            .constraintEqualToAnchor(&settings_inner.widthAnchor())
            .setActive(true);

        let hide_switch = add_toggle_row(
            &settings_inner,
            "Hide icon when no session is active",
            sel!(hideToggled:),
            None,
        );
        let hide_note = make_wrapping_note(
            mtm,
            "Reopen Awake to show the icon.",
            &NSColor::secondaryLabelColor(),
        );
        hide_note.setHidden(true);
        settings_inner.addArrangedSubview(&hide_note);

        let auto_note = make_wrapping_note(
            mtm,
            "Unplugging only stops sessions that started automatically.",
            &NSColor::secondaryLabelColor(),
        );
        auto_note.setHidden(true);
        settings_inner.addArrangedSubview(&auto_note);

        let system_accent_switch = add_toggle_row(
            &settings_inner,
            "Use system accent color",
            sel!(accentToggled:),
            Some("Turn off to use Awake’s orange accent."),
        );

        let settings_mid_div = make_separator(mtm);
        settings_inner.addArrangedSubview(&settings_mid_div);
        settings_mid_div
            .widthAnchor()
            .constraintEqualToAnchor(&settings_inner.widthAnchor())
            .setActive(true);

        let updates_switch = add_toggle_row(
            &settings_inner,
            "Auto-check for updates",
            sel!(autoUpdatesToggled:),
            Some("Checks GitHub Releases once a month. Nothing installs automatically."),
        );

        let update_avail_row = make_hstack(mtm, 6.0);
        let update_avail_label =
            make_label(mtm, "Awake available", &body_font, &NSColor::labelColor());
        let update_avail_dot = make_dot(mtm);
        let update_install_btn = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Update"),
                Some(target),
                Some(sel!(installUpdate:)),
                mtm,
            )
        };
        update_install_btn.setBezelStyle(NSBezelStyle::Push);
        update_install_btn.setControlSize(NSControlSize::Small);
        update_install_btn.setTranslatesAutoresizingMaskIntoConstraints(false);
        set_capsule_shape(&update_install_btn);
        update_avail_row.addArrangedSubview(&update_avail_label);
        update_avail_row.addArrangedSubview(&update_avail_dot);
        update_avail_row.addArrangedSubview(&make_spacer(mtm));
        update_avail_row.addArrangedSubview(&update_install_btn);
        update_avail_row.setHidden(true);
        settings_inner.addArrangedSubview(&update_avail_row);
        update_avail_row
            .widthAnchor()
            .constraintEqualToAnchor(&settings_inner.widthAnchor())
            .setActive(true);

        let update_avail_subnote = make_wrapping_note(mtm, "", &NSColor::secondaryLabelColor());
        update_avail_subnote.setHidden(true);
        settings_inner.addArrangedSubview(&update_avail_subnote);

        let update_idle_row = make_hstack(mtm, 6.0);
        let update_idle_label = make_label(
            mtm,
            "Awake",
            &subtitle_font,
            &NSColor::secondaryLabelColor(),
        );
        let check_updates_btn = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Check for Updates"),
                Some(target),
                Some(sel!(checkUpdates:)),
                mtm,
            )
        };
        check_updates_btn.setBezelStyle(NSBezelStyle::Push);
        check_updates_btn.setControlSize(NSControlSize::Small);
        check_updates_btn.setTranslatesAutoresizingMaskIntoConstraints(false);
        set_capsule_shape(&check_updates_btn);
        update_idle_row.addArrangedSubview(&update_idle_label);
        update_idle_row.addArrangedSubview(&make_spacer(mtm));
        update_idle_row.addArrangedSubview(&check_updates_btn);
        settings_inner.addArrangedSubview(&update_idle_row);
        update_idle_row
            .widthAnchor()
            .constraintEqualToAnchor(&settings_inner.widthAnchor())
            .setActive(true);

        settings_section.addArrangedSubview(&settings_inner);
        settings_inner
            .widthAnchor()
            .constraintEqualToAnchor(&settings_section.widthAnchor())
            .setActive(true);

        root_stack.addArrangedSubview(&settings_section);
        settings_section
            .widthAnchor()
            .constraintEqualToAnchor_constant(&root_stack.widthAnchor(), -28.0)
            .setActive(true);

        // === FOOTER ===
        let footer_div = make_separator(mtm);
        root_stack.addArrangedSubview(&footer_div);
        footer_div
            .widthAnchor()
            .constraintEqualToAnchor_constant(&root_stack.widthAnchor(), -28.0)
            .setActive(true);

        let footer = make_hstack(mtm, 5.0);
        footer.setEdgeInsets(NSEdgeInsets {
            top: 6.0,
            left: 0.0,
            bottom: 6.0,
            right: 0.0,
        });
        footer
            .heightAnchor()
            .constraintGreaterThanOrEqualToConstant(34.0)
            .setActive(true);

        // Layered Settings icon container (gearshape + 30% gearshape.fill <-> chevron.up morph)
        let icon_box = NSView::new(mtm);
        icon_box.setTranslatesAutoresizingMaskIntoConstraints(false);
        icon_box.widthAnchor().constraintEqualToConstant(16.0).setActive(true);
        icon_box.heightAnchor().constraintEqualToConstant(16.0).setActive(true);

        let gear_container = NSView::initWithFrame(
            NSView::alloc(mtm),
            CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(16.0, 16.0)),
        );
        gear_container.setWantsLayer(true);
        let gear_fill = make_symbol_view(mtm, "gearshape.fill", 16.0);
        gear_fill.setAlphaValue(0.3);
        let gear_outline = make_symbol_view(mtm, "gearshape", 16.0);
        gear_container.addSubview(&gear_fill);
        gear_container.addSubview(&gear_outline);
        for v in [&gear_fill, &gear_outline] {
            v.centerXAnchor()
                .constraintEqualToAnchor(&gear_container.centerXAnchor())
                .setActive(true);
            v.centerYAnchor()
                .constraintEqualToAnchor(&gear_container.centerYAnchor())
                .setActive(true);
        }

        let chevron_icon = make_symbol_view(mtm, "chevron.up", 16.0);
        chevron_icon.setWantsLayer(true);
        chevron_icon.setAlphaValue(0.0);
        set_layer_scale(&chevron_icon, 0.65);

        icon_box.addSubview(&gear_container);
        icon_box.addSubview(&chevron_icon);
        chevron_icon
            .centerXAnchor()
            .constraintEqualToAnchor(&icon_box.centerXAnchor())
            .setActive(true);
        chevron_icon
            .centerYAnchor()
            .constraintEqualToAnchor(&icon_box.centerYAnchor())
            .setActive(true);

        let settings_btn = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Settings"),
                Some(target),
                Some(sel!(toggleSettings:)),
                mtm,
            )
        };
        settings_btn.setBordered(false);
        settings_btn.setFont(Some(&body_font));
        settings_btn.setTranslatesAutoresizingMaskIntoConstraints(false);

        let footer_update_dot = make_dot(mtm);
        footer_update_dot.setHidden(true);

        let quit_btn = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("Quit Awake"),
                Some(target),
                Some(sel!(quitApp:)),
                mtm,
            )
        };
        quit_btn.setBordered(false);
        quit_btn.setFont(Some(&body_font));
        quit_btn.setKeyEquivalent(&NSString::from_str("q"));
        quit_btn.setTranslatesAutoresizingMaskIntoConstraints(false);

        footer.addArrangedSubview(&icon_box);
        footer.addArrangedSubview(&settings_btn);
        footer.addArrangedSubview(&footer_update_dot);
        footer.addArrangedSubview(&make_spacer(mtm));
        footer.addArrangedSubview(&quit_btn);
        root_stack.addArrangedSubview(&footer);
        footer
            .widthAnchor()
            .constraintEqualToAnchor_constant(&root_stack.widthAnchor(), -28.0)
            .setActive(true);

        controller.setView(&root_view);

        Self {
            controller,
            root_stack,
            title_label,
            startup_spinner,
            subtitle_label,
            action_button,
            seg_backdrop,
            duration_segments,
            seg_fade: RefCell::new(SegmentFadeState {
                emphasis: [-1.0; 7],
                start: [0.0; 7],
                selected: 0,
                began_at: None,
            }),
            closed_row,
            closed_switch,
            closed_section,
            display_row,
            display_switch,
            display_note,
            last_display_note: RefCell::new(String::new()),
            helper_row,
            thermal_note,
            info_note,
            settings_section,
            login_switch,
            auto_switch,
            cutoff_popup,
            hide_switch,
            hide_note,
            auto_note,
            system_accent_switch,
            updates_switch,
            update_avail_row,
            update_avail_label,
            update_avail_dot,
            update_install_btn,
            update_avail_subnote,
            update_idle_row,
            update_idle_label,
            last_update_label: RefCell::new(String::new()),
            settings_btn,
            gear_container,
            chevron_icon,
            footer_update_dot,
            quit_btn,
            initialized: Cell::new(false),
            last_show_details: Cell::new(false),
        }
    }

    /// Advances the 0.21s smoothstep duration segment emphasis fade when active.
    /// Returns `true` while animation is still in progress.
    pub fn tick_animations(&self) -> bool {
        let mut st = self.seg_fade.borrow_mut();
        let Some(began) = st.began_at else {
            return false;
        };
        let t = ((monotonic_secs() - began) / SEGMENT_FADE_DURATION).clamp(0.0, 1.0);
        let progress = t * t * (3.0 - 2.0 * t);
        let selected = st.selected;
        for (i, choice) in DurationChoice::ALL.iter().enumerate() {
            let target = if i == selected { 1.0 } else { 0.0 };
            let val = st.start[i] + (target - st.start[i]) * progress;
            if (st.emphasis[i] - val).abs() > 1e-4 {
                st.emphasis[i] = val;
                let img = render_segment_image(*choice, val);
                self.duration_segments
                    .setImage_forSegment(Some(&img), i as isize);
            }
        }
        if t >= 1.0 {
            st.began_at = None;
            false
        } else {
            true
        }
    }

    fn highlight_segments(&self, selected: usize, animated: bool) {
        let mut st = self.seg_fade.borrow_mut();
        if !animated || reduce_motion_enabled() || st.emphasis[0] < 0.0 {
            st.selected = selected;
            st.began_at = None;
            for (i, choice) in DurationChoice::ALL.iter().enumerate() {
                let target = if i == selected { 1.0 } else { 0.0 };
                if (st.emphasis[i] - target).abs() > 1e-4 {
                    st.emphasis[i] = target;
                    let img = render_segment_image(*choice, target);
                    self.duration_segments
                        .setImage_forSegment(Some(&img), i as isize);
                }
            }
        } else if st.selected != selected {
            st.start = st.emphasis;
            st.selected = selected;
            st.began_at = Some(monotonic_secs());
        }
    }

    pub fn sync(&self, model: &AwakeModel) {
        let animate = self.initialized.get();
        let accent = if model.use_awake_accent {
            awake_orange()
        } else {
            NSColor::controlAccentColor()
        };

        let is_dark = self
            .root_stack
            .effectiveAppearance()
            .name()
            .isEqualToString(unsafe { NSAppearanceNameDarkAqua });
        self.seg_backdrop.setHidden(!is_dark);

        // Header
        self.title_label
            .setStringValue(&NSString::from_str(model.title()));
        self.startup_spinner.setHidden(!model.showing_startup);
        if model.showing_startup {
            unsafe { self.startup_spinner.startAnimation(None) };
        } else {
            unsafe { self.startup_spinner.stopAnimation(None) };
        }
        self.subtitle_label
            .setStringValue(&NSString::from_str(&model.subtitle()));

        if model.active() {
            self.action_button.setTitle(&NSString::from_str("Stop"));
            self.action_button.setImage(None);
            self.action_button.setBezelColor(None);
            self.action_button.setContentTintColor(None);
            self.action_button.setEnabled(true);
            self.action_button.setKeyEquivalent(&NSString::from_str(""));
        } else {
            self.action_button.setTitle(&NSString::from_str("Start"));
            if model.power.ac {
                let plug = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &NSString::from_str("powerplug.portrait.fill"),
                    None,
                );
                self.action_button.setImage(plug.as_deref());
            } else {
                self.action_button.setImage(None);
            }
            self.action_button.setBezelColor(Some(&accent));
            self.action_button
                .setContentTintColor(Some(&NSColor::whiteColor()));
            self.action_button.setKeyEquivalent(&NSString::from_str("\r"));
            self.action_button.setEnabled(
                !model.needs_power() && !(model.closed_mode && !model.helper_ready),
            );
        }

        // Duration segments with 0.21s smoothstep emphasis fade
        let seg_idx = model.selected_duration().index();
        if self.duration_segments.selectedSegment() != seg_idx as isize {
            self.duration_segments.setSelectedSegment(seg_idx as isize);
        }
        self.highlight_segments(seg_idx, animate);

        // Main toggles
        self.closed_switch.set_use_orange(model.use_awake_accent);
        self.closed_switch.set_on(model.closed_mode, animate);
        self.closed_switch.set_enabled(!model.active());
        self.closed_row.setToolTip(Some(&NSString::from_str(
            if model.active() {
                "Stop the session to change this setting."
            } else {
                "Keep your Mac running with the lid closed."
            },
        )));

        animate_hidden(&self.closed_section, !model.closed_mode, animate);
        self.display_switch.set_use_orange(model.use_awake_accent);
        self.display_switch.set_on(model.keep_display, animate);
        self.display_switch.set_enabled(!model.requesting_display);
        self.display_row.setToolTip(Some(&NSString::from_str(
            if model.keep_display && !model.external_display {
                "Raise brightness manually after reopening. macOS controls screen locking."
            } else {
                "macOS controls screen locking."
            },
        )));

        let next_note = DisplayPolicy::note(model.keep_display, model.external_display);
        if *self.last_display_note.borrow() != next_note {
            *self.last_display_note.borrow_mut() = next_note.to_string();
            if animate && !reduce_motion_enabled() {
                let lbl = self.display_note.clone();
                let s = NSString::from_str(next_note);
                let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
                    let ctx = unsafe { ctx.as_ref() };
                    ctx.setDuration(DISCLOSURE_DURATION);
                    ctx.setAllowsImplicitAnimation(true);
                    lbl.setStringValue(&s);
                });
                NSAnimationContext::runAnimationGroup_completionHandler(&block, None);
            } else {
                self.display_note
                    .setStringValue(&NSString::from_str(next_note));
            }
        }
        self.helper_row
            .setHidden(model.helper_ready || model.active());

        self.thermal_note
            .setHidden(!(model.active() && model.thermal.elevated()));
        if model.info.is_empty() {
            self.info_note.setHidden(true);
        } else {
            self.info_note
                .setStringValue(&NSString::from_str(&model.info));
            self.info_note.setHidden(false);
        }

        // Settings section
        animate_hidden(&self.settings_section, !model.show_details, animate);
        for sw in [
            &self.login_switch,
            &self.auto_switch,
            &self.hide_switch,
            &self.system_accent_switch,
            &self.updates_switch,
        ] {
            sw.set_use_orange(model.use_awake_accent);
        }
        self.login_switch.set_on(model.login, animate);
        self.auto_switch.set_on(model.automatic, animate);
        self.cutoff_popup.selectItemWithTag(model.cutoff as isize);
        self.hide_switch.set_on(model.hide, animate);
        animate_hidden(&self.hide_note, !model.hide, animate);
        animate_hidden(&self.auto_note, !model.automatic, animate);
        self.system_accent_switch
            .set_on(!model.use_awake_accent, animate);
        self.updates_switch.set_on(model.monthly_updates, animate);

        // Updates with 0.18s opacity crossfade on feedback changes
        self.update_avail_dot.setFillColor(&accent);
        self.footer_update_dot.setFillColor(&accent);
        if let Some(ref ver) = model.available_version {
            self.update_avail_row.setHidden(false);
            self.update_idle_row.setHidden(true);
            self.update_avail_label
                .setStringValue(&NSString::from_str(&format!("Awake {ver} available")));
            self.update_install_btn.setBezelColor(Some(&accent));
            self.update_install_btn.setEnabled(!model.active());
            if model.active() {
                self.update_avail_subnote
                    .setStringValue(&NSString::from_str("Stop the session to update."));
                self.update_avail_subnote.setHidden(false);
            } else if let Some(ref err) = model.install_error {
                self.update_avail_subnote
                    .setStringValue(&NSString::from_str(err));
                self.update_avail_subnote.setHidden(false);
            } else {
                self.update_avail_subnote.setHidden(true);
            }
        } else {
            self.update_avail_row.setHidden(true);
            self.update_avail_subnote.setHidden(true);
            self.update_idle_row.setHidden(false);
            let txt = model
                .update_feedback
                .clone()
                .unwrap_or_else(|| format!("Awake {}", model.installed_version));
            if *self.last_update_label.borrow() != txt {
                *self.last_update_label.borrow_mut() = txt.clone();
                if animate && !reduce_motion_enabled() {
                    let lbl = self.update_idle_label.clone();
                    let s = NSString::from_str(&txt);
                    lbl.setAlphaValue(0.25);
                    lbl.setStringValue(&s);
                    let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
                        let ctx = unsafe { ctx.as_ref() };
                        ctx.setDuration(FEEDBACK_FADE_DURATION);
                        ctx.setAllowsImplicitAnimation(true);
                        unsafe {
                            let animator: Retained<NSView> = msg_send![&*lbl, animator];
                            animator.setAlphaValue(1.0);
                        }
                    });
                    NSAnimationContext::runAnimationGroup_completionHandler(&block, None);
                } else {
                    self.update_idle_label
                        .setStringValue(&NSString::from_str(&txt));
                }
            }
        }

        // Footer gearshape <-> chevron.up scale & opacity morph (0.34s)
        if !animate || self.last_show_details.get() != model.show_details {
            self.last_show_details.set(model.show_details);
            let show_details = model.show_details;
            let gear = self.gear_container.clone();
            let chev = self.chevron_icon.clone();
            if animate && !reduce_motion_enabled() {
                let block = RcBlock::new(move |ctx: NonNull<NSAnimationContext>| {
                    let ctx = unsafe { ctx.as_ref() };
                    ctx.setDuration(DISCLOSURE_DURATION);
                    ctx.setAllowsImplicitAnimation(true);
                    unsafe {
                        let ga: Retained<NSView> = msg_send![&*gear, animator];
                        let ca: Retained<NSView> = msg_send![&*chev, animator];
                        ga.setAlphaValue(if show_details { 0.0 } else { 1.0 });
                        ca.setAlphaValue(if show_details { 1.0 } else { 0.0 });
                    }
                    set_layer_scale(&gear, if show_details { 0.65 } else { 1.0 });
                    set_layer_scale(&chev, if show_details { 1.0 } else { 0.65 });
                });
                NSAnimationContext::runAnimationGroup_completionHandler(&block, None);
            } else {
                gear.setAlphaValue(if show_details { 0.0 } else { 1.0 });
                chev.setAlphaValue(if show_details { 1.0 } else { 0.0 });
                set_layer_scale(&gear, if show_details { 0.65 } else { 1.0 });
                set_layer_scale(&chev, if show_details { 1.0 } else { 0.65 });
            }
        }

        let show_dot = !model.show_details && model.available_version.is_some();
        animate_hidden(&self.footer_update_dot, !show_dot, animate);
        self.settings_btn.setToolTip(Some(&NSString::from_str(
            if show_dot {
                "Update available"
            } else {
                "Settings"
            },
        )));
        self.quit_btn.setToolTip(Some(&NSString::from_str(
            if model.active() {
                "Quitting ends this session."
            } else {
                "Quit Awake"
            },
        )));

        self.root_stack.layoutSubtreeIfNeeded();
        self.initialized.set(true);
    }

    pub fn fitting_size(&self) -> CGSize {
        self.root_stack.layoutSubtreeIfNeeded();
        let size = self.root_stack.fittingSize();
        CGSize::new(PANEL_WIDTH, size.height.ceil().max(180.0))
    }
}
