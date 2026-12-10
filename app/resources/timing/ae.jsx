// Sketchbench timing data for After Effects (File > Scripts > Run Script File...).
// Adds null layers with markers and sliders to the active comp, or to a new comp when none is active.
// Expression examples:
//   thisComp.layer("SB beat").effect("hit")("Slider") * 20 + 100   (1 on the beat, fades in 0.25 s)
//   thisComp.layer("SB beat").effect("count")("Slider")            (number of hits so far)
// This file is ASCII on purpose: Japanese text is written as \uXXXX so no encoding can break it.
(function () {
  var D = __DATA__;
  var FPS = D.fps[0] / D.fps[1];

  function sec(frame) { return frame / FPS; }

  function addNull(comp, name) {
    var n = comp.layers.addNull(comp.duration);
    n.name = "SB " + name;
    return n;
  }

  function addMarker(layer, frame, duration, comment) {
    var m = new MarkerValue(comment);
    m.duration = sec(duration);
    layer.marker.setValueAtTime(sec(frame), m);
  }

  function addSlider(layer, name, keys, type) {
    var fx = layer.property("ADBE Effect Parade").addProperty("ADBE Slider Control");
    fx.name = name;
    var p = layer.property("ADBE Effect Parade").property(name).property(1);
    var times = [], values = [];
    for (var i = 0; i < keys.length; i++) {
      times.push(sec(keys[i][0]));
      values.push(keys[i][1]);
    }
    p.setValuesAtTimes(times, values);
    for (var k = 1; k <= p.numKeys; k++) p.setInterpolationTypeAtKey(k, type);
  }

  function addFootage(comp) {
    var here = new File($.fileName).parent;
    var file = new File(here.fsName + "/" + D.footage.path);
    if (!file.exists) return;
    var io = new ImportOptions(file);
    if (D.footage.sequence) {
      io.sequence = true;
      io.forceAlphabetical = false;
    }
    var item = app.project.importFile(io);
    var src = item.mainSource;
    if (D.footage.sequence) src.conformFrameRate = D.footage.fps[0] / D.footage.fps[1];
    if (src.hasAlpha) {
      if (D.footage.alpha === "straight") src.alphaMode = AlphaMode.STRAIGHT;
      else if (D.footage.alpha === "premultiplied") {
        src.alphaMode = AlphaMode.PREMULTIPLIED;
        src.premulColor = [0, 0, 0];
      } else src.alphaMode = AlphaMode.IGNORE;
    }
    comp.layers.add(item).moveToEnd();
  }

  app.beginUndoGroup("Sketchbench");
  try {
    var comp = app.project.activeItem;
    if (!(comp instanceof CompItem)) {
      comp = app.project.items.addComp(D.name, D.width, D.height, 1, sec(D.frames), FPS);
      comp.openInViewer();
    }
    if (D.footage) addFootage(comp);
    var i, j, n;
    for (i = D.clips.length - 1; i >= 0; i--) {
      n = addNull(comp, D.clips[i].name);
      for (j = 0; j < D.clips[i].marks.length; j++) addMarker(n, D.clips[i].marks[j][0], D.clips[i].marks[j][1], D.clips[i].marks[j][2]);
    }
    for (i = D.hits.length - 1; i >= 0; i--) {
      n = addNull(comp, D.hits[i].name);
      for (j = 0; j < D.hits[i].marks.length; j++) addMarker(n, D.hits[i].marks[j][0], 0, D.hits[i].marks[j][1]);
      addSlider(n, "hit", D.hits[i].hit, KeyframeInterpolationType.LINEAR);
      addSlider(n, "count", D.hits[i].count, KeyframeInterpolationType.HOLD);
    }
    if (D.markers.length) {
      n = addNull(comp, "markers");
      for (j = 0; j < D.markers.length; j++) addMarker(n, D.markers[j][0], D.markers[j][1], D.markers[j][2]);
    }
  } finally {
    app.endUndoGroup();
  }
})();
