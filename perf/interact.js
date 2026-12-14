(() => {
  const ms = (count,fn) => {
    const start = performance.now();
    for (let i=0;i<count;i++) fn(i);
    return (performance.now()-start)/count;
  };
  try {
    const project = {id:"p",title:"Travel"};
    const threads = Array.from({length:600},(_,i)=>({
      id:String(i), title:"Tokyo itinerary " + i, status:"completed",
      updated:"2025-01-01T00:00:00Z", project
    }));
    routes.update({projects:[project],threads,history:{}});
    select({x:100,y:120,w:400,h:240});
    const metrics = {shared:performance.getEntriesByName("sharedFrame").length};
    gesture = {mode:"resize",bar:toolbar.getBoundingClientRect()};
    form.hidden = true;
    metrics.resize = ms(240,i => {
      rect.w = 400 + i%80;
      layout();
      box.getBoundingClientRect();
    });
    gesture = null;
    tools();
    layout();
    const line = [[0,120]];
    edits.push({line});
    redraw();
    metrics.pen = ms(360,i => {
      line.push([i,120+Math.sin(i/12)*60]);
      paint(line.slice(-2));
    });
    edits.pop();
    routes.open();
    const field = document.querySelector(".search input");
    const search = value => {
      field.value = value;
      field.dispatchEvent(new Event("input"));
      document.querySelector("#projects").getBoundingClientRect();
    };
    metrics.search = ms(6,i=>search(i%2 ? "tokyo" : "tok"));
    if (document.querySelectorAll("#projects [role=option]").length!==600) throw Error("Incomplete results");
    metrics.narrow = ms(12,i=>search(i%2 ? "tok 124" : "tok 122"));
    if (document.querySelectorAll("#projects [role=option]").length!==1) throw Error("Wrong result");
    routes.close();
    const screen = $("#screen").getContext("2d");
    for (const [x,y] of [[0,0],[width-1,height-1]]) {
      if (!screen.getImageData(x,y,1,1).data.every(v=>v===255)) throw Error("Wrong pixels");
    }
    invoke("measured",{metrics});
  } catch (error) {
    invoke("measured",{metrics:{[String(error)]:1}});
  }
})();
