# Sketchbench のタイミングデータ(Blender 用)。Scripting ワークスペースのテキストエディタで開いて実行する。
#  - マーカーとクリップは、タイムラインのマーカーになる
#  - 拍とイベントは、エンプティ「SB 名前」のカスタムプロパティのキーフレームになる
#      hit    起きた瞬間にその強さ(0〜1)になり、0.25秒で0に戻る
#      count  それまでに起きた回数
#  - クリップのトラックも、エンプティの index(何番目のクリップか。0から。ないときは -1)になる
# ほかのプロパティを動かすには、エンプティの hit を右クリックして「新規ドライバーとしてコピー」し、相手に貼る。
import json

import bpy

# True なら、シーンの fps・解像度・フレーム範囲を作品に合わせる。False なら触らず、キーを今のシーンの fps に換算して打つ
MATCH_SCENE = True

D = json.loads(__DATA__)

scene = bpy.context.scene
fps = D["fps"][0] / D["fps"][1]
start = scene.frame_start
if MATCH_SCENE:
    scene.render.fps = round(fps)
    scene.render.fps_base = round(fps) / fps
    scene.render.resolution_x = D["width"]
    scene.render.resolution_y = D["height"]
    scene.frame_end = start + D["frames"] - 1
    ratio = 1.0
else:
    ratio = scene.render.fps / scene.render.fps_base / fps


def at(frame):
    return start + frame * ratio


def fcurves_of(ob):
    """オブジェクトのアクションのFカーブ(Blender 5.0 からは、スロットごとのチャンネルバッグにある)"""
    ad = ob.animation_data
    if hasattr(ad.action, "fcurves"):
        return ad.action.fcurves
    return ad.action.layers[0].strips[0].channelbag(ad.action_slot).fcurves


def key(ob, prop, keys, interpolation):
    ob[prop] = float(keys[0][1])
    path = f'["{prop}"]'
    ob.keyframe_insert(path, frame=at(keys[0][0]))
    fc = fcurves_of(ob).find(path)
    points = fc.keyframe_points
    points.add(len(keys) - 1)
    points.foreach_set("co", [x for f, v in keys for x in (at(f), v)])
    for p in points:
        p.interpolation = interpolation
    fc.update()


col = bpy.data.collections.new(f"Sketchbench {D['name']}")
scene.collection.children.link(col)


def empty(name):
    ob = bpy.data.objects.new(f"SB {name}", None)
    col.objects.link(ob)
    return ob


for f, _, name in D["markers"]:
    scene.timeline_markers.new(name, frame=round(at(f)))
for h in D["hits"]:
    ob = empty(h["name"])
    key(ob, "hit", h["hit"], "LINEAR")
    key(ob, "count", h["count"], "CONSTANT")
for c in D["clips"]:
    key(empty(c["name"]), "index", c["index"], "CONSTANT")
    for f, _, text in c["marks"]:
        scene.timeline_markers.new(text, frame=round(at(f)))
