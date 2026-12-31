try{
  var r=document.documentElement,t=localStorage.getItem("vyrn.theme");
  if(t==="light"||t==="dark")r.setAttribute("data-theme",t);
  if(sessionStorage.getItem("vyrn.mast")==="compact")r.classList.add("idecompact");
  r.setAttribute("data-js","on")
}catch(e){
  document.documentElement.setAttribute("data-js","on")
};
(function(){
  var asked=false;
  function check(){
    var at=/assets\/[0-9a-f]+\//.exec(document.head.innerHTML);
    if(asked||!at)return;
    asked=true;
    fetch(location.href,{cache:"reload"}).then(function(r){return r.ok?r.text():""}).then(function(t){
      if(t&&t.indexOf(at[0])<0)location.reload()
    },function(){})
  }
  addEventListener("error",function(e){if(e.target!==window)check()},true);
  addEventListener("vyrn:missing",check)
})()
