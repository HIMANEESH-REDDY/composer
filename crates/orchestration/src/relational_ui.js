"use strict";
const operations=document.getElementById("operations");
const status=document.getElementById("status");
async function start(){
  const response=await fetch("/manifest.json",{redirect:"error"});
  if(!response.ok) throw Error("Unable to load operations");
  const manifest=await response.json();
  for(const [path,route] of Object.entries(manifest)){
    const section=document.createElement("section");
    const heading=document.createElement("h2");
    heading.textContent=route.table+" / "+route.operation;
    const form=document.createElement("form");
    form.dataset.operation=route.name;
    const controls=[];
    for(const [field,type] of Object.entries(route.request)){
      const label=document.createElement("label");
      label.textContent=field;
      const input=document.createElement("input");
      input.name=field;
      input.type=type==="boolean"?"checkbox":type==="integer"?"number":"text";
      if(type==="integer"){input.required=true;input.step="1";input.min="-9007199254740991";input.max="9007199254740991"}
      if(type==="text")input.maxLength=256;
      label.append(input);form.append(label);controls.push([field,type,input]);
    }
    const button=document.createElement("button");button.type="submit";button.textContent=route.operation;
    const output=document.createElement("pre");output.setAttribute("role","status");
    form.append(button);section.append(heading,form,output);operations.append(section);
    form.addEventListener("submit",async event=>{
      event.preventDefault();button.disabled=true;
      try{
        const body=Object.fromEntries(controls.map(([name,type,input])=>[name,type==="integer"?Number(input.value):type==="boolean"?input.checked:input.value]));
        const reply=await fetch(path,{method:"POST",headers:{"Content-Type":"application/json"},body:JSON.stringify(body),redirect:"error"});
        const data=await reply.json();
        output.textContent=reply.ok?JSON.stringify(data,null,2):"Error "+reply.status+": "+data.error;
      }catch(error){output.textContent="Request failed: "+error.message}finally{button.disabled=false}
    });
  }
  status.textContent="Ready";
}
start().catch(error=>status.textContent=error.message);
