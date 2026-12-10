/* Read-only ZMK Studio extension for ALI's layout overlay. */

#include <pb_encode.h>
#include <zephyr/devicetree.h>
#include <zmk/events/layer_state_changed.h>
#include <zmk/keymap.h>
#include <zmk/studio/rpc.h>

/* ALI listens for about four seconds. Keep normal typing free of Studio
 * traffic when nobody has requested the overlay. */
K_TIMER_DEFINE(ali_layer_watch, NULL, NULL);

static uint32_t active_layer_id(void) {
    return zmk_keymap_layer_index_to_id(zmk_keymap_highest_layer_active());
}

static zmk_studio_Response ali_get_active_layer(const zmk_studio_Request *req) {
    k_timer_start(&ali_layer_watch, K_MSEC(4500), K_NO_WAIT);
    return ZMK_RPC_RESPONSE(keymap, ali_get_active_layer, active_layer_id());
}

ZMK_RPC_SUBSYSTEM_HANDLER(keymap, ali_get_active_layer, ZMK_STUDIO_RPC_HANDLER_SECURED);

#if DT_HAS_COMPAT_STATUS_OKAY(zmk_combos)
#define ACTION(node) DT_PHANDLE_BY_IDX(node, bindings, 0)
#define SWITCHES_LAYER(node)                                                                     \
    UTIL_OR(DT_NODE_HAS_COMPAT(ACTION(node), zmk_behavior_momentary_layer),                        \
            DT_NODE_HAS_COMPAT(ACTION(node), zmk_behavior_to_layer))
#define CHORD(node)                                                                              \
    COND_CODE_1(SWITCHES_LAYER(node),                                                              \
                (COND_CODE_1(DT_NODE_HAS_PROP(node, layers), (),                                   \
                             ({DT_PHA_BY_IDX(node, bindings, 0, param1),                           \
                               DT_PROP_LEN(node, key_positions),                                 \
                               (const uint32_t[])DT_PROP(node, key_positions)},))), ())

static const struct layer_chord {
    uint32_t layer;
    size_t count;
    const uint32_t *positions;
} chords[] = {
    /* A sentinel also allows a keyboard with zero matching combos. */
    {0, 0, NULL},
    DT_FOREACH_CHILD_STATUS_OKAY(DT_INST(0, zmk_combos), CHORD)
};

static bool encode_positions(pb_ostream_t *stream, const pb_field_t *field, void *const *arg) {
    const struct layer_chord *chord = *arg;
    for (size_t i = 0; i < chord->count; i++) {
        if (!pb_encode_tag_for_field(stream, field) ||
            !pb_encode_varint(stream, chord->positions[i])) {
            return false;
        }
    }
    return true;
}

static bool encode_chords(pb_ostream_t *stream, const pb_field_t *field, void *const *arg) {
    for (size_t i = 1; i < ARRAY_SIZE(chords); i++) {
        zmk_keymap_AliLayerChord chord = zmk_keymap_AliLayerChord_init_zero;
        chord.layer = chords[i].layer;
        chord.positions.funcs.encode = encode_positions;
        chord.positions.arg = (void *)&chords[i];
        if (!pb_encode_tag_for_field(stream, field) ||
            !pb_encode_submessage(stream, &zmk_keymap_AliLayerChord_msg, &chord)) {
            return false;
        }
    }
    return true;
}
#endif

static zmk_studio_Response ali_get_layer_chords(const zmk_studio_Request *req) {
    zmk_keymap_AliLayerChords result = zmk_keymap_AliLayerChords_init_zero;
#if DT_HAS_COMPAT_STATUS_OKAY(zmk_combos)
    result.chords.funcs.encode = encode_chords;
#endif
    return ZMK_RPC_RESPONSE(keymap, ali_get_layer_chords, result);
}

ZMK_RPC_SUBSYSTEM_HANDLER(keymap, ali_get_layer_chords, ZMK_STUDIO_RPC_HANDLER_SECURED);

static int map_active_layer(const zmk_event_t *event, zmk_studio_Notification *notification) {
    if (!as_zmk_layer_state_changed(event) || k_timer_remaining_get(&ali_layer_watch) == 0 ||
        zmk_studio_core_get_lock_state() != ZMK_STUDIO_CORE_LOCK_STATE_UNLOCKED) {
        return -ENOTSUP;
    }
    *notification = ZMK_RPC_NOTIFICATION(keymap, ali_active_layer, active_layer_id());
    return 0;
}

ZMK_RPC_EVENT_MAPPER(ali_active_layer, map_active_layer, zmk_layer_state_changed);
