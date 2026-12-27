// SPDX-License-Identifier: MIT OR Apache-2.0

use proptest::prelude::*;
use zdashstitch_template_import::{
    ExportSyntax::{Json, Xml, Yaml},
    dashboard_file::{FileAction, apply_edits, edited_copy, inspect},
};

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn supported_edits_survive_every_writer(
        suffix in "[a-zA-Z0-9._-]{1,28}",
        title in "[a-zA-Zа-яА-Я0-9 &<>:?#'\\-]{0,40}",
        x in 0u32..=30, y in 0u32..=59, period in prop::sample::select(vec![10u32,30,60,120,600,1800,3600]),
        autoplay in any::<bool>(), duplicate in any::<bool>()
    ) {
        let target = format!("New-{suffix}");
        for (syntax, source) in [
            (Json,include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json").as_slice()),
            (Yaml,include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.yaml").as_slice()),
            (Xml,include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.xml").as_slice()),
        ] {
            let mut view = inspect(source, syntax)?;
            prop_assert_eq!(edited_copy(source, syntax, &view)?, source);
            let unchanged = view[1].clone();
            let dash = &mut view[0];
            dash.display_period=period;
            dash.auto_start=autoplay;
            dash.pages[0].name=title.clone();
            let graph=&mut dash.pages[0].widgets[1];
            graph.name=title.clone();
            graph.x=12+x;
            graph.y=y;
            graph.hosts[0].host=target.clone();
            let mut actions = vec![FileAction::ReplaceHost{dashboard:0,from:"synthetic".into(),to:target.clone()}];
            if duplicate {
                dash.pages.push(dash.pages[0].clone());
                actions.push(FileAction::CopyPage{dashboard:0,page:0});
            }
            let copy = apply_edits(source,syntax,&view,&actions)?;
            let read = inspect(&copy,syntax)?;
            prop_assert_eq!(&read, &view);
            prop_assert_eq!(&read[1], &unchanged);
            prop_assert_eq!(std::str::from_utf8(&copy)?.matches("example.count[1]").count(),1+usize::from(duplicate));
            prop_assert_eq!(edited_copy(&copy,syntax,&read)?,copy);
        }
    }

    #[test]
    fn geometry_never_wraps_or_overlaps_and_hosts_require_an_action(
        x in prop_oneof![0u32..80,any::<u32>()], y in prop_oneof![0u32..72,any::<u32>()],
        w in 0u32..80,h in 0u32..70
    ) {
        let source=include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json");
        let mut v=inspect(source,Json)?;
        let graph=&mut v[0].pages[0].widgets[1];
        graph.x=x;
        graph.y=y;
        graph.w=w;
        graph.h=h;
        let inside=w>0 && h>0 && u64::from(x)+u64::from(w)<=72 && u64::from(y)+u64::from(h)<=64;
        prop_assert_eq!(edited_copy(source,Json,&v).is_ok(),inside && (x>=12 || y>=4));
        v[0].pages[0].widgets[1].hosts[0].host="Other".into();
        prop_assert!(edited_copy(source,Json,&v).is_err());
    }
}
