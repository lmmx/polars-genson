import Lean
import Lean.Util.CollectAxioms

open Lean

private def isFirstParty (modName : Name) : Bool :=
  match modName with
  | .str (.str .anonymous "Genson") _ => true
  | .str .anonymous "Genson" => true
  | _ => false

private def isGensonConst (n : Name) : Bool :=
  let s := n.toString
  s.startsWith "Genson." || s == "Genson"

private def isInternalName (n : Name) : Bool :=
  n.isInternal || n.isInternalDetail ||
    match n with
    | .str _ s =>
        s.startsWith "_" || s.startsWith "eq_" || s.startsWith "match_" ||
        s.startsWith "proof_" || s.startsWith "brecOn" || s.startsWith "below" ||
        s.startsWith "casesOn" || s.startsWith "recOn" || s.startsWith "noConfusion" ||
        s.startsWith "sizeOf_spec" || s.startsWith "injEq" || s.startsWith "decEq" ||
        s == "rec" || s == "ctorIdx" || s == "mk"
    | _ => false

private def jsonEscape (s : String) : String :=
  String.join <| s.toList.map fun
    | '"' => "\\\""
    | '\\' => "\\\\"
    | '\n' => "\\n"
    | '\r' => "\\r"
    | '\t' => "\\t"
    | c => String.singleton c

private def jStr (s : String) : String := "\"" ++ jsonEscape s ++ "\""

private def jArr (xs : List String) : String :=
  "[" ++ String.intercalate "," xs ++ "]"

private partial def collectDirectDeps (cinfo : ConstantInfo) : List Name :=
  let e := cinfo.type
  let ev := cinfo.value?
  let s1 := e.getUsedConstantsAsSet
  let s2 := match ev with | some v => v.getUsedConstantsAsSet | none => {}
  (s1.toList ++ s2.toList).eraseDups

private def kindOf (ci : ConstantInfo) : String :=
  match ci with
  | .thmInfo _ => "theorem"
  | .defnInfo _ => "def"
  | .inductInfo _ => "inductive"
  | .ctorInfo _ => "ctor"
  | .recInfo _ => "recursor"
  | .axiomInfo _ => "axiom"
  | .opaqueInfo _ => "opaque"
  | .quotInfo _ => "quot"

def main (args : List String) : IO Unit := do
  initSearchPath (← findSysroot)
  let env ← importModules #[{ module := `Genson, importAll := true }] {}
  let mode := args.headD "json"
  let modNames := env.allImportedModuleNames
  let mut pubThms : Array (Name × String × List Name) := #[]
  let mut totalFP := 0
  let mut pubThmCount := 0
  let mut privThmCount := 0
  let mut pubDefCount := 0
  let mut privDefCount := 0
  let mut inductCount := 0
  let mut ctorCount := 0
  let mut recCount := 0
  let mut axiomCount := 0
  let mut opaqueCount := 0
  let mut nonStdAxioms : Array (String × List String) := #[]
  let mut importedMods : Array String := #[]
  let mut mathlibMods : Array String := #[]
  let mut firstPartyModSet : NameSet := {}
  let mut firstPartyIdxs : Array (Nat × String) := #[]
  for idx in [0:modNames.size] do
    let m := modNames[idx]!
    if isFirstParty m then
      firstPartyModSet := firstPartyModSet.insert m
      firstPartyIdxs := firstPartyIdxs.push (idx, m.toString)
    else
      let ms := m.toString
      importedMods := importedMods.push ms
      if ms.startsWith "Mathlib." || ms == "Mathlib" then
        mathlibMods := mathlibMods.push ms

  let stdAxioms : List Name := [`propext, `Classical.choice, `Quot.sound]
  let mut firstPartyNames : NameSet := {}
  let mut depMap : Std.HashMap Name (List Name) := {}
  let mut infoList : Array (Name × String × String × Bool) := #[]

  for (idx, mStr) in firstPartyIdxs do
    if h : idx < env.header.moduleData.size then
      let md := env.header.moduleData[idx]
      for i in [0:md.constNames.size] do
        let n := md.constNames[i]!
        let ci := md.constants[i]!
        totalFP := totalFP + 1
        let isPriv := isPrivateName n
        let k := kindOf ci
        firstPartyNames := firstPartyNames.insert n
        depMap := depMap.insert n (collectDirectDeps ci)
        infoList := infoList.push (n, mStr, k, isPriv)
        match ci with
        | .thmInfo _ =>
            if isPriv then privThmCount := privThmCount + 1
            else
              pubThmCount := pubThmCount + 1
              let (axs, _) ← (Lean.collectAxioms n : CoreM (Array Name)).toIO { fileName := "<audit>", fileMap := default } { env := env }
              let axs := axs.toList
              pubThms := pubThms.push (n, mStr, axs)
              let bad := axs.filter (fun a => !stdAxioms.contains a)
              if !bad.isEmpty then
                nonStdAxioms := nonStdAxioms.push (n.toString, bad.map Name.toString)
        | .defnInfo _ =>
            if isPriv then privDefCount := privDefCount + 1
            else pubDefCount := pubDefCount + 1
        | .inductInfo _ => inductCount := inductCount + 1
        | .ctorInfo _ => ctorCount := ctorCount + 1
        | .recInfo _ => recCount := recCount + 1
        | .axiomInfo _ => axiomCount := axiomCount + 1
        | .opaqueInfo _ => opaqueCount := opaqueCount + 1
        | .quotInfo _ => pure ()

  if mode == "axioms" then
    let sorted := pubThms.qsort (fun a b => a.1.toString < b.1.toString)
    for (n, m, axs) in sorted do
      let axStr := "[" ++ String.intercalate ", " ((axs.map Name.toString).mergeSort (· < ·)) ++ "]"
      IO.println s!"{n} ({m}): {axStr}"
  else
    -- Compute reachability from major roots (all non-internal public theorems in Genson.*)
    let roots := pubThms.filter (fun (n, _, _) => !isInternalName n) |>.map (·.1)
    let mut visited : NameSet := {}
    let mut stack : List Name := roots.toList
    while !stack.isEmpty do
      match stack with
      | [] => break
      | cur :: rest =>
          stack := rest
          if visited.contains cur then continue
          visited := visited.insert cur
          if let some ds := depMap[cur]? then
            for d in ds do
              if firstPartyNames.contains d && !visited.contains d then
                stack := d :: stack
    let mut pubThmNoInternal := 0
    for (n, _, _) in pubThms do
      if !isInternalName n then pubThmNoInternal := pubThmNoInternal + 1
    let mut badEntries : List String := []
    for (n, bs) in nonStdAxioms do
      badEntries := badEntries ++ ["{\"name\":" ++ jStr n ++ ",\"axioms\":" ++ jArr (bs.map jStr) ++ "}"]
    IO.println ("{" ++
      "\"first_party_modules\":" ++ toString firstPartyModSet.size ++ "," ++
      "\"imported_modules_total\":" ++ toString importedMods.size ++ "," ++
      "\"imported_mathlib_modules\":" ++ toString mathlibMods.size ++ "," ++
      "\"elaborated_first_party_constants\":" ++ toString totalFP ++ "," ++
      "\"public_theorems_all\":" ++ toString pubThmCount ++ "," ++
      "\"public_theorems_non_internal\":" ++ toString pubThmNoInternal ++ "," ++
      "\"private_theorems\":" ++ toString privThmCount ++ "," ++
      "\"public_defs\":" ++ toString pubDefCount ++ "," ++
      "\"private_defs\":" ++ toString privDefCount ++ "," ++
      "\"inductives\":" ++ toString inductCount ++ "," ++
      "\"ctors\":" ++ toString ctorCount ++ "," ++
      "\"recursors\":" ++ toString recCount ++ "," ++
      "\"axioms_declared\":" ++ toString axiomCount ++ "," ++
      "\"opaques_declared\":" ++ toString opaqueCount ++ "," ++
      "\"reachable_from_public_thms\":" ++ toString visited.size ++ "," ++
      "\"non_standard_axiom_theorems\":" ++ jArr badEntries ++
      "}")
