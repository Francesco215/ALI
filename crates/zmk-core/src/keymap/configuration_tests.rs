use super::*;

const SOURCE: &str = r#"#define LOWER 1
/ {
    keymap {
        compatible = "zmk,keymap";
        base { bindings = <&kp A &kp B &kp C>; };
        lower { bindings = <&trans &trans &trans>; };
        raise { bindings = <&trans &trans &trans>; };
        adjust { bindings = <&trans &trans &trans>; };
    };
};
"#;

fn binding(source: &str) -> Binding {
    Binding::parse(source).unwrap()
}

fn cells(definition: &mut Definition, field: Field, values: &[&str]) {
    definition.set(
        field,
        Some(Value::Cells(values.iter().map(|&s| s.to_string()).collect())),
    );
}

fn actions(definition: &mut Definition, values: &[&str]) {
    definition.set(
        Field::Bindings,
        Some(Value::Bindings(values.iter().map(|s| binding(s)).collect())),
    );
}

#[test]
fn definitions_can_be_added_and_assigned_without_rewriting_layers() {
    let source = SOURCE.replace('\n', "\r\n");
    let mut keymap = Keymap::parse(&source).unwrap();

    let mut combo = keymap.new_definition(DefinitionKind::Combo);
    cells(&mut combo, Field::Keys, &["0", "1"]);
    cells(&mut combo, Field::Layers, &["LOWER"]);
    actions(&mut combo, &["&kp ESC"]);
    keymap.set_definition(&combo).unwrap();

    let mut rule = keymap.new_definition(DefinitionKind::ConditionalLayer);
    cells(&mut rule, Field::IfLayers, &["LOWER", "2"]);
    cells(&mut rule, Field::ThenLayer, &["3"]);
    keymap.set_definition(&rule).unwrap();

    let mut hold = keymap.new_definition(DefinitionKind::HoldTap);
    cells(&mut hold, Field::HoldKeys, &["2"]);
    keymap.set_definition(&hold).unwrap();

    let mut sequence = keymap.new_definition(DefinitionKind::Macro);
    actions(
        &mut sequence,
        &["&macro_param_1to1", "&kp MACRO_PLACEHOLDER", "&kp ENT"],
    );
    keymap.set_definition(&sequence).unwrap();

    assert!(
        keymap
            .source()
            .starts_with(source.strip_suffix("};\r\n").unwrap())
    );
    assert!(!keymap.source().replace("\r\n", "").contains('\n'));
    assert!(keymap.source().contains("layers = <LOWER>;"));
    assert!(keymap.source().contains("if-layers = <LOWER 2>;"));
    assert!(keymap.source().contains("hold-trigger-key-positions = <2>;"));
    assert!(
        keymap
            .source()
            .contains("compatible = \"zmk,behavior-macro-one-param\";")
    );
    assert_eq!(keymap.definitions().len(), 4);
    assert_eq!(
        keymap
            .definitions()
            .iter()
            .find(|d| d.name() == sequence.name())
            .unwrap()
            .parameters(),
        1
    );
    keymap.set_binding(0, 0, &binding("&hold_tap_1 LCTRL A")).unwrap();
    keymap.set_binding(0, 1, &binding("&my_macro_1 B")).unwrap();
    let before = keymap.source().to_string();

    let mut edit = keymap
        .definitions()
        .iter()
        .find(|d| d.name() == sequence.name())
        .unwrap()
        .clone();
    actions(&mut edit, &["&kp A"]);
    assert!(
        keymap
            .set_definition(&edit)
            .unwrap_err()
            .message
            .contains("in use")
    );
    assert!(
        keymap
            .remove_definition(edit.id().unwrap())
            .unwrap_err()
            .message
            .contains("in use")
    );
    assert_eq!(keymap.source(), before);
}

#[test]
fn patches_only_changed_cells_and_macro_steps() {
    let source = format!(
        r#"{SOURCE}
/ {{
    combos {{
        compatible = "zmk,combos";
        escape {{
            key-positions = <0 /* first */ 1>; // chord
            bindings = <&kp ESC>;
            timeout-ms = <40>; // preferred speed
            require-prior-idle-ms = <75>;
        }};
    }};
    macros {{
        sample: sample {{
            compatible = "zmk,behavior-macro";
            #binding-cells = <0>;
            bindings = <&kp A>, /* keep this */
                       <&kp B>, // next
                       <&kp C>;
        }};
    }};
}};
"#
    );
    let mut keymap = Keymap::parse(&source).unwrap();
    let mut combo = keymap.definitions()[0].clone();
    cells(&mut combo, Field::Timeout, &["60"]);
    keymap.set_definition(&combo).unwrap();
    assert_eq!(keymap.source(), source.replace("<40>", "<60>"));
    let mut sequence = keymap.definitions()[1].clone();
    actions(&mut sequence, &["&kp A", "&kp X", "&kp B", "&kp C"]);
    keymap.set_definition(&sequence).unwrap();
    assert_eq!(
        keymap.source(),
        source.replace("<40>", "<60>").replace("<&kp B>", "<&kp X &kp B>")
    );
    let mut sequence = keymap.definitions()[1].clone();
    actions(&mut sequence, &["&kp A", "&kp X", "&kp B", "&kp Z"]);
    keymap.set_definition(&sequence).unwrap();
    assert_eq!(
        keymap.source(),
        source
            .replace("<40>", "<60>")
            .replace("<&kp B>", "<&kp X &kp B>")
            .replace("<&kp C>", "<&kp Z>")
    );
}

#[test]
fn catches_invalid_drafts_before_touching_source() {
    let mut keymap = Keymap::parse(SOURCE).unwrap();
    let mut combo = keymap.new_definition(DefinitionKind::Combo);
    cells(&mut combo, Field::Keys, &["1", "99"]);
    actions(&mut combo, &["&kp ESC"]);
    assert!(keymap.set_definition(&combo).is_err());
    let mut rule = keymap.new_definition(DefinitionKind::ConditionalLayer);
    cells(&mut rule, Field::IfLayers, &["LOWER"]);
    cells(&mut rule, Field::ThenLayer, &["1"]);
    assert!(keymap.set_definition(&rule).is_err());
    let mut sequence = keymap.new_definition(DefinitionKind::Macro);
    actions(&mut sequence, &["&macro_param_1to2", "&kp A"]);
    assert!(keymap.set_definition(&sequence).is_err());
    assert_eq!(keymap.source(), SOURCE);
}

#[test]
fn macros_used_by_absolute_path_cannot_be_removed_or_change_arity() {
    let source = SOURCE.replace("<&kp A &kp B &kp C>", "<&{/macros/sample} &kp B &kp C>");
    let source = format!(
        r#"{source}
/ {{
    macros {{
        sample: sample {{
            compatible = "zmk,behavior-macro";
            #binding-cells = <0>;
            bindings = <&kp A>;
        }};
    }};
}};
"#
    );
    let mut keymap = Keymap::parse(&source).unwrap();
    let mut definition = keymap.definitions()[0].clone();
    assert!(keymap.remove_definition(definition.id().unwrap()).is_err());
    actions(&mut definition, &["&macro_param_1to1", "&kp MACRO_PLACEHOLDER"]);
    assert!(keymap.set_definition(&definition).is_err());
    assert_eq!(keymap.source(), source);
}

#[test]
fn encoder_edit_keeps_other_layers_and_knobs_using_the_old_behavior() {
    let source = SOURCE
        .replace(
            "base { bindings = <&kp A &kp B &kp C>; };",
            "base { bindings = <&kp A &kp B &kp C>; sensor-bindings = <&volume &inc_dec_kp PG_UP PG_DN>; };",
        )
        .replace(
            "lower { bindings = <&trans &trans &trans>; };",
            "lower { bindings = <&trans &trans &trans>; sensor-bindings = <&volume>; };",
        );
    let source = format!(
        r#"{source}
/ {{
    behaviors {{
        volume: volume {{
            compatible = "zmk,behavior-sensor-rotate-var";
            #sensor-binding-cells = <2>;
            bindings = <&kp>, <&kp>;
            tap-ms = <12>;
        }};
    }};
}};
"#
    )
    .replace("&volume ", "&volume C_VOL_UP C_VOL_DN ")
    .replace("<&volume>", "<&volume C_VOL_DN C_VOL_UP>");
    let mut keymap = Keymap::parse(&source).unwrap();
    let [cw, ccw] = keymap.encoder_actions(0, 0).unwrap();
    assert_eq!(
        (cw.to_source().as_str(), ccw.to_source().as_str()),
        ("&kp C_VOL_UP", "&kp C_VOL_DN")
    );
    assert_eq!(keymap.encoder_count(), 2);

    let actions = [binding("&mo 1"), binding("&kp ESC")];
    keymap.set_encoder(0, 0, Some(&actions)).unwrap();
    assert!(keymap.source().contains("sensor-bindings = <&ali_knob_1_1"));
    assert_eq!(keymap.source().matches("tap-ms = <12>;").count(), 2);
    assert!(
        keymap
            .source()
            .contains("sensor-bindings = <&volume C_VOL_DN C_VOL_UP>;")
    );
    assert_eq!(keymap.encoder_actions(0, 1).unwrap()[0].to_source(), "&kp PG_UP");

    let actions = [binding("&mo 2"), binding("&kp ESC")];
    keymap.set_encoder(0, 0, Some(&actions)).unwrap();
    assert_eq!(
        keymap
            .source()
            .matches("compatible = \"zmk,behavior-sensor-rotate\"")
            .count(),
        1
    );
    assert_eq!(keymap.encoder_actions(0, 0).unwrap()[0].to_source(), "&mo 2");
    assert!(keymap.set_encoder(0, 0, None).is_err());
    keymap.set_encoder(0, 1, None).unwrap();
    assert_eq!(keymap.encoder_bindings(0).unwrap().len(), 1);

    keymap
        .set_encoder(2, 0, Some(&[binding("&kp A"), binding("&kp B")]))
        .unwrap();
    assert!(keymap.source().contains("sensor-bindings = <&inc_dec_kp A B>;"));
    keymap.set_encoder(2, 0, None).unwrap();
    assert!(keymap.encoder_bindings(2).unwrap().is_empty());
}
