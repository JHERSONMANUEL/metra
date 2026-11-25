use super::*;

/// The file `old_format.bix` holds: written by Metra 0.0.93 before the format had its own crate.
fn old_sample() -> ProjectFile {
    ProjectFile {
        app: "0.0.93".into(),
        project: ProjectInfo { name: "Casa de prueba".into(), client: Some("Cliente".into()), start_date: Some("2025-01-02".into()), term_days: Some(90), ..Default::default() },
        formula: Some(FormulaInfo { area: Some(2), month: Some("2025-03".into()) }),
        inputs: vec![
            InputInfo { name: "Operario".into(), unit: "hh".into(), kind: "labor".into(), price: 25.5, index: Some("47".into()) },
            InputInfo { name: "Cemento Portland tipo I".into(), unit: "bls".into(), kind: "material".into(), price: 28.5, index: Some("21".into()) },
            InputInfo { name: "Herramientas manuales".into(), unit: "%mo".into(), kind: "equipment".into(), price: 0., index: None },
        ],
        items: vec![
            ItemInfo { code: "01".into(), name: "OBRAS PROVISIONALES".into(), title: true, productivity: 1., hours: 8., ..Default::default() },
            ItemInfo {
                code: "01.01".into(),
                name: "Concreto f'c=175 kg/cm² en ñandú".into(),
                unit: "m3".into(),
                productivity: 12.,
                hours: 8.,
                specs: "Según planos".into(),
                quantities: vec![MeasureInfo { description: "Eje A".into(), times: 2., count: 1., length: Some(4.5), width: Some(0.25), height: None, formula: None }],
                ..Default::default()
            },
        ],
        subitems: vec![SubitemInfo { name: "Mortero 1:4".into(), unit: "m3".into(), productivity: 1., hours: 8., specs: String::new() }],
        acus: vec![
            AcuInfo { item: "01.01".into(), subitem: false, input: "Operario".into(), quantity: 0.6667, crew: 1., waste: 0. },
            AcuInfo { item: "01.01".into(), subitem: false, input: "Cemento Portland tipo I".into(), quantity: 8.43, crew: 0., waste: 5. },
            AcuInfo { item: "01.01".into(), subitem: false, input: "Herramientas manuales".into(), quantity: 3., crew: 0., waste: 0. },
        ],
        subs: vec![SubInfo { item: "01.01".into(), subitem: false, sub: "Mortero 1:4".into(), sub_is_subitem: true, quantity: 0.02, waste: 0. }],
        overheads: vec![OverheadInfo {
            section: "fixed".into(),
            kind: "row".into(),
            name: "Ingeniero residente".into(),
            unit: "mes".into(),
            quantity: 1.,
            months: Some(3.),
            share: 100.,
            price: 8000.,
        }],
        footer: vec![FooterInfo { alias: "GG".into(), name: "Gastos generales".into(), method: "percent".into(), value: 10., formula: String::new(), highlight: false, index: Some("39".into()) }],
        schedule: None,
    }
}

#[test]
fn a_file_reads_back_and_a_damaged_or_foreign_one_is_refused() {
    let file = ProjectFile {
        app: "test".into(),
        project: ProjectInfo { name: "Casa".into(), term_days: Some(180), ..Default::default() },
        inputs: vec![InputInfo { name: "Cemento".into(), unit: "bls".into(), kind: "material".into(), price: 28.5, index: Some("21".into()) }],
        items: vec![ItemInfo { code: "01".into(), name: "OBRAS".into(), title: true, ..Default::default() }],
        footer: vec![FooterInfo { alias: "UT".into(), name: "Utilidad".into(), method: "percent".into(), value: 10., ..Default::default() }],
        ..Default::default()
    };
    let bytes = file.encode().unwrap();
    assert!(bytes.starts_with(MAGIC));
    assert_eq!(ProjectFile::decode(&bytes).unwrap(), file);

    assert_eq!(ProjectFile::decode(b"hola").unwrap_err(), FileError::NotMetra);
    let mut damaged = bytes;
    let last = damaged.len() - 3;
    damaged[last] ^= 0xff;
    assert_eq!(ProjectFile::decode(&damaged).unwrap_err(), FileError::Broken);
}

#[test]
fn a_file_written_before_the_move_reads_the_same_and_writes_the_same_bytes() {
    let bytes = include_bytes!("old_format.bix");
    let file = ProjectFile::decode(bytes).unwrap();
    assert_eq!(file, old_sample());
    assert_eq!(file.encode().unwrap(), bytes);
}

#[test]
fn the_file_is_much_smaller_than_its_json() {
    let items: Vec<ItemInfo> = (0..2_000)
        .map(|n| ItemInfo {
            code: format!("01.{:02}.{:02}", n / 98 % 99 + 1, n % 98 + 1),
            name: format!("Concreto f'c=210 kg/cm2 en elemento número {n}"),
            unit: "m3".into(),
            productivity: 2.,
            hours: 8.,
            ..Default::default()
        })
        .collect();
    let file = ProjectFile { items, ..Default::default() };
    let json = serde_json::to_vec(&file).unwrap().len();
    let packed = file.encode().unwrap().len();
    assert!(packed * 4 < json, "{packed} bytes packed from {json} of JSON");
}

#[test]
fn every_reference_must_be_in_the_file() {
    let file = old_sample();
    assert_eq!(file.check(), Ok(()));
    let refused = |change: fn(&mut ProjectFile), what: &str| {
        let mut file = old_sample();
        change(&mut file);
        assert_eq!(file.check(), Err(FileError::Inconsistent(what.into())));
    };
    refused(|file| file.acus[0].input = "Arena".into(), "insumo Arena");
    refused(|file| file.acus[0].item = "02.01".into(), "partida 02.01");
    refused(|file| file.subs[0].sub = "Mortero 1:5".into(), "subpartida Mortero 1:5");
    refused(|file| file.overheads[0].section = "otra".into(), "sección otra");
    refused(|file| file.overheads[0].kind = "otro".into(), "gasto otro");
    let task = |item: &str, from: &str| TaskInfo { item: item.into(), links: vec![LinkInfo { from: from.into(), kind: "fs".into(), lag: 0, calendar: false }], ..Default::default() };
    let code = old_sample().items.iter().find(|item| !item.title).map(|item| item.code.clone()).unwrap();
    let mut file = old_sample();
    file.schedule = Some(ScheduleInfo { week: 0b1_1111, tasks: vec![task(&code, &code)], ..Default::default() });
    assert_eq!(file.check(), Ok(()));
    file.schedule = Some(ScheduleInfo { tasks: vec![task(&code, "09.09")], ..Default::default() });
    assert_eq!(file.check(), Err(FileError::Inconsistent("partida 09.09".into())));
}
