//! Resizable sidebar width policy and real egui panel. The central page keeps
//! its own viewport; intrinsic child overflow remains inside the scroll area.
use eframe::egui;
use crate::text::Text;
const DEFAULT:f32=195.0;
const MIN:f32=164.0;
const MAX:f32=420.0;
fn wanted_id()->egui::Id {egui::Id::new("sidebar").with("explicit_sidebar_width")}
fn valid_width(width:f32)->Option<f32>{(width.is_finite()&&(MIN..=MAX).contains(&width)).then_some(width)}
// Only the explicit preference is persisted, never the temporary clamped panel width.
pub(super) fn desired(ctx:&egui::Context)->f32{
    ctx.data_mut(|d|d.get_temp::<f32>(wanted_id())).and_then(valid_width).unwrap_or(DEFAULT)
}
pub(super) fn restore(ctx:&egui::Context,width:Option<f32>){
    if let Some(width)=width.and_then(valid_width){ctx.data_mut(|d|d.insert_temp(wanted_id(),width));}
}
/// Explicit presets provide a keyboard-focusable alternative to the drag-only
/// divider. The preference is independent of the current window clamp.
fn width_choices(ui:&mut egui::Ui,english:bool)->[egui::Response;4]{
    let desired=desired(ui.ctx());
    [(MIN,Text::SidebarWidthCompact),(DEFAULT,Text::SidebarWidthDefault),
        (320.,Text::SidebarWidthWide),(MAX,Text::SidebarWidthMaximum)].map(|(width,label)|{
        let response=ui.selectable_label((desired-width).abs()<0.5,
            format!("{} ({width:.0})",label.get(english)));
        if response.clicked(){restore(ui.ctx(),Some(width));ui.close_menu();ui.ctx().request_repaint();}
        response
    })
}
pub(super) fn width_menu(ui:&mut egui::Ui,english:bool){
    ui.menu_button(Text::SidebarWidth.get(english),|ui|{let _=width_choices(ui,english);});
}
fn limits(available:f32)->(f32,f32){
    let w=if available.is_finite(){available.max(0.0)}else{0.0};
    // Reserve 360 points of content where practical; a very narrow window
    // retains at least 45% of its width for the central page.
    let max=(w-360.0).max(w*0.35).min(MAX).min(w*0.55);
    (MIN.min(max),max)
}
pub(super) fn show<R>(ctx:&egui::Context,hint:&str,contents:impl FnOnce(&mut egui::Ui)->R)->egui::InnerResponse<egui::scroll_area::ScrollAreaOutput<R>>{
    let available=ctx.available_rect();let(min,max)=limits(available.width());
    let id=egui::Id::new("sidebar");let wanted_id=wanted_id();
    // egui 0.29's PanelState remembers the *clamped* previous width. Keep a
    // separate per-window preference and only update it on actual resizing,
    // so maximizing a narrowed window restores the user's chosen width.
    let desired=desired(ctx);
    let mut rect=available;rect.max.x=rect.min.x+desired.clamp(min,max);
    ctx.data_mut(|d|d.insert_persisted(id,egui::containers::panel::PanelState{rect}));
    let result=egui::SidePanel::left("sidebar").default_width(DEFAULT).width_range(min..=max)
        .resizable(max>min).show_separator_line(true)
        .frame(egui::Frame::none().fill(egui::Color32::from_rgb(14,18,26)).inner_margin(egui::Margin::same(12.0)))
        .show(ctx,|ui|egui::ScrollArea::both().id_salt("sidebar-scroll").auto_shrink([false,false])
            .show_viewport(ui,|ui,viewport|{ui.set_width(viewport.width().max(1.0));ui.style_mut().wrap_mode=Some(egui::TextWrapMode::Wrap);contents(ui)}));
    // This is the resize interaction ID of the pinned egui 0.29 SidePanel.
    // The full mouse regression below exercises the actual panel interaction.
    let last_click_id=id.with("divider_previous_click");
    let resize=ctx.read_response(id.with("__resize"));
    if max>min && !hint.is_empty(){if let Some(response)=&resize{response.clone().on_hover_text(hint);}}
    let (focused,released,clicked,double_clicked)=ctx.input(|i|{
        let p=&i.pointer;let primary=egui::PointerButton::Primary;
        (i.focused,p.button_released(primary),p.button_clicked(primary),p.button_double_clicked(primary))
    });
    let eligible=max>min&&focused;
    if eligible&&resize.as_ref().is_some_and(|r|r.dragged()){
        let width=result.response.rect.width();if width.is_finite(){ctx.data_mut(|d|d.insert_temp(wanted_id,width.clamp(MIN,MAX)));}
    }
    // SidePanel's handle has Sense::drag(), not Sense::click(). Use the raw
    // primary click together with ownership of that drag, and require both
    // clicks to belong to the handle (not a neighboring navigation button).
    if !eligible||released{
        let on_divider=eligible&&clicked&&resize.as_ref().is_some_and(|r|r.drag_stopped_by(egui::PointerButton::Primary));
        let previous=ctx.data_mut(|d|d.get_temp::<bool>(last_click_id)).unwrap_or(false);
        if on_divider&&previous&&double_clicked{
            ctx.data_mut(|d|d.insert_temp(wanted_id,DEFAULT));
            ctx.data_mut(|d|d.insert_temp(last_click_id,false));
            ctx.request_repaint();
        }else{
            ctx.data_mut(|d|d.insert_temp(last_click_id,on_divider));
        }
    }
    result
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn restored_preference_survives_a_narrow_first_frame(){
        let old=egui::Context::default();restore(&old,Some(340.));let saved=desired(&old);
        let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);restore(&ctx,Some(saved));
        for (window,expected) in [(640.,limits(640.).1),(1024.,340.)]{
            let mut width=0.;let _=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(window,800.))),..Default::default()},|ctx|{width=show(ctx,"",|ui|{ui.label("example");}).response.rect.width();});
            assert!((width-expected).abs()<2.,"{width}/{expected}");assert_eq!(desired(&ctx),saved);
        }
        for bad in [None,Some(f32::NAN),Some(f32::INFINITY),Some(100.),Some(900.)]{let ctx=egui::Context::default();restore(&ctx,bad);assert_eq!(desired(&ctx),DEFAULT);}
    }
    #[test]fn keyboard_width_presets_survive_window_clamping_and_restore(){
        let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);
        let frame=|w:f32,focus:Option<usize>,events:Vec<egui::Event>|{
            let mut width=0.;let _=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(w,800.))),events,..Default::default()},|ctx|{
                egui::TopBottomPanel::top("test_width").show(ctx,|ui|{let choices=width_choices(ui,true);if let Some(index)=focus{choices[index].request_focus();}});
                width=show(ctx,"",|ui|{ui.label("navigation");}).response.rect.width();
            });width
        };
        let enter=||egui::Event::Key{key:egui::Key::Enter,physical_key:Some(egui::Key::Enter),pressed:true,repeat:false,modifiers:egui::Modifiers::NONE};
        assert!((frame(640.,Some(3),vec![])-DEFAULT).abs()<2.);
        let narrow=frame(640.,None,vec![enter()]);assert_eq!(desired(&ctx),MAX);assert!(narrow<=limits(640.).1+1.);
        assert!((frame(1024.,None,vec![])-MAX).abs()<2.);
        let _=frame(1024.,Some(1),vec![]);
        let width=frame(1024.,None,vec![enter()]);assert_eq!(desired(&ctx),DEFAULT);assert!((width-DEFAULT).abs()<2.);
    }
    #[test]fn bounds_keep_central_page_visible(){for w in [0.,100.,400.,640.,860.,1024.,1920.,4096.,f32::NAN]{let(lo,hi)=limits(w);assert!(lo>=0.&&hi>=lo&&hi<=MAX);if w.is_finite(){assert!(hi<=w*0.55+0.001);if w>=600.{assert!(w-hi>=360.0);}}}assert_eq!(limits(860.),(MIN,MAX));}
    #[test]fn actual_mouse_drag_expands_and_clamps_sidebar(){
        let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);
        let frame=|w:f32,events:Vec<egui::Event>|{let mut rects=None;let _=ctx.run(egui::RawInput{focused:true,screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(w,800.))),events,..Default::default()},|ctx|{
            let side=show(ctx,"",|ui|{ui.label("Launch / Stop");ui.label("Ordinary wrapped navigation");});let central=egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx,|ui|ui.min_rect().left());rects=Some((side.response.rect.right(),central.inner));
        });rects.unwrap()};
        let initial=frame(1024.,vec![]);assert!((initial.0-DEFAULT).abs()<1.0);assert!((initial.0-initial.1).abs()<1.0);
        let from=egui::pos2(initial.0,300.);let end=egui::pos2(340.,300.);
        let press=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let _=frame(1024.,vec![egui::Event::PointerMoved(from)]);
        let _=frame(1024.,vec![press(from,true)]);
        let _=frame(1024.,vec![egui::Event::PointerMoved(end)]);
        let _=frame(1024.,vec![]);
        let _=frame(1024.,vec![press(end,false)]);
        let expanded=frame(1024.,vec![]);assert!((expanded.0-340.).abs()<3.,"{expanded:?}");assert!((expanded.0-expanded.1).abs()<1.0);
        let narrow=frame(640.,vec![]);assert!(narrow.0<=limits(640.).1+1.);assert!((narrow.0-narrow.1).abs()<1.0);
        let restored=frame(1024.,vec![]);assert!((restored.0-expanded.0).abs()<3.,"width lost after shrink: {restored:?}");assert!((restored.0-restored.1).abs()<1.0);
        let from=egui::pos2(restored.0,300.);let end=egui::pos2(230.,300.);
        let _=frame(1024.,vec![egui::Event::PointerMoved(from)]);let _=frame(1024.,vec![press(from,true)]);
        let _=frame(1024.,vec![egui::Event::PointerMoved(end)]);let _=frame(1024.,vec![]);let _=frame(1024.,vec![press(end,false)]);
        let adjusted=frame(1024.,vec![]);assert!((adjusted.0-230.).abs()<3.,"{adjusted:?}");
        let _=frame(400.,vec![]);let restored=frame(1024.,vec![]);assert!((restored.0-adjusted.0).abs()<3.);
    }
    #[test]fn double_click_resets_only_the_divider(){
        let ctx=egui::Context::default();ctx.style_mut(|s|s.animation_time=0.0);restore(&ctx,Some(340.));
        let mut time=1.0;let mut frame=|events:Vec<egui::Event>|{time+=0.04;let mut width=0.;let _=ctx.run(egui::RawInput{focused:true,time:Some(time),screen_rect:Some(egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(1024.,800.))),events,..Default::default()},|ctx|{width=show(ctx,"",|ui|{ui.label("navigation");}).response.rect.width();let _=egui::CentralPanel::default().show(ctx,|ui|{ui.label("content");});});width};
        let press=|pos,pressed|egui::Event::PointerButton{pos,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE};
        let initial=frame(vec![]);assert!((initial-340.).abs()<1.);
        let inside=egui::pos2(100.,300.);let divider=egui::pos2(initial,300.);
        for p in [inside,divider]{let _=frame(vec![egui::Event::PointerMoved(p)]);let _=frame(vec![press(p,true)]);let _=frame(vec![press(p,false)]);}
        assert!((frame(vec![])-340.).abs()<2.,"a click away from the separator must not count");
        for _ in 0..15{let _=frame(vec![]);}
        for _ in 0..2{let _=frame(vec![egui::Event::PointerMoved(divider)]);let _=frame(vec![press(divider,true)]);let _=frame(vec![press(divider,false)]);}
        assert!((frame(vec![])-DEFAULT).abs()<2.,"double click did not restore the default");assert_eq!(desired(&ctx),DEFAULT);
    }
}
