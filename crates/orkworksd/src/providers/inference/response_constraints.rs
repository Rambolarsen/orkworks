//! Static shapes for explicitly constrained native Codex assessment calls.
use super::{invalid, ProviderOperationError};
use crate::providers::native_inference::NativeResponseShape;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn prose() -> Value {
    json!({"type":"string", "description":"A single-line declarative description using nouns for execution concerns; avoid the words run, execute, invoke, make, just, pass and successful. Never include literal commands, tool actions, code or claims that checks were performed. Proposed validation stays unverified."})
}
fn references() -> Value {
    json!({"type":"array", "items":{"type":"string"}})
}
fn target_surface() -> Value {
    json!({"type":"string", "enum":["instructions","skill","test","tooling","documentation"]})
}
fn title() -> Value {
    json!({"type":"string", "description":"A short noun phrase naming the workflow concern, not an instruction or executable command."})
}
fn nullable(object: Value) -> Value {
    json!({"anyOf":[object,{"type":"null"}]})
}

fn schema(shape: NativeResponseShape) -> Value {
    match shape {
        NativeResponseShape::ImprovementEvidenceV1 => json!({
            "type":"object","additionalProperties":false,
            "required":["version","repositoryReads","knowledgePageIds","finish"],
            "properties":{
                "version":{"type":"integer","enum":[1]},
                "repositoryReads":{"type":"array","items":{"type":"object","additionalProperties":false,
                    "required":["fileId","offset","length"],"properties":{"fileId":{"type":"integer"},"offset":{"type":"integer"},"length":{"type":"integer"}}}},
                "knowledgePageIds":references(),"finish":{"type":"boolean"}
            }
        }),
        NativeResponseShape::ImprovementFinalV1 => {
            let readiness = schema(NativeResponseShape::ReadinessV1);
            let ranking = json!({"type":"string","enum":["low","medium","high"]});
            json!({"type":"object","additionalProperties":false,
                "required":["version","summary","concepts","opportunities","preferredOpportunityId","noProposalReason","limitations"],
                "properties":{
                    "version":{"type":"integer","enum":[1]},"summary":prose(),
                    "concepts":readiness["properties"]["concepts"],
                    "opportunities":{"type":"array","items":{"type":"object","additionalProperties":false,
                        "required":["id","targetSurface","title","summary","mechanism","benefit","evidenceStrength","effort","risk","reversibility","repositoryFactHashes","knowledgePageIds","validation","rollback"],
                        "properties":{"id":{"type":"string"},"targetSurface":target_surface(),"title":title(),"summary":prose(),"mechanism":prose(),"benefit":prose(),
                            "evidenceStrength":{"type":"string","enum":["observed_problem","supported_hypothesis","investigation_needed"]},
                            "effort":ranking,"risk":ranking,"reversibility":ranking,
                            "repositoryFactHashes":references(),"knowledgePageIds":references(),"validation":prose(),"rollback":prose()}}},
                    "preferredOpportunityId":nullable(json!({"type":"string"})),"noProposalReason":nullable(prose()),"limitations":{"type":"array","items":prose()}
                }
            })
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        NativeResponseShape::ReadinessInvestigationV1 => json!({
            "type":"object","additionalProperties":false,
            "required":["version","conceptPageIds","requestedFileIds"],
            "properties":{"version":{"type":"integer","enum":[1]},
                "conceptPageIds":{"type":"array","items":{"type":"string"},"description":"One to three distinct supplied signed concept page IDs."},
                "requestedFileIds":{"type":"array","items":{"type":"integer"},"description":"Zero to eight distinct supplied numeric catalog IDs."}}
        }),
        #[cfg(all(windows, target_arch = "x86_64"))]
        NativeResponseShape::ReadinessDiscoveryV2 => {
            json!({"type":"object","additionalProperties":false,"required":["version","preferredFileIds"],"properties":{"version":{"type":"integer","enum":[2]},"preferredFileIds":{"type":"array","items":{"type":"integer"}}}})
        }
        NativeResponseShape::ReadinessV1 => {
            let rated = json!({"type":"object","additionalProperties":false,"required":["conceptId","maturity","confidence","repositoryFactIds","rubricPageId","rationale","limits","nextTransition","unassessedReason"],"properties":{
                "conceptId":{"type":"string"},"maturity":{"type":"integer","minimum":0,"maximum":4},"confidence":{"type":"string","enum":["low","medium","high"]},"repositoryFactIds":{"type":"array","items":{"type":"integer"}},"rubricPageId":{"type":"string"},"rationale":prose(),"limits":{"type":"array","items":prose()},"nextTransition":{"type":"string","description":"A prospective noun phrase beginning Evidence of, describing the next supported level. No completed-check claims, literal commands or instructions. Use usage for descriptive usage, not ambiguous use."},"unassessedReason":{"type":"null"}
            }});
            let mut unassessed = rated.clone();
            unassessed["properties"]["maturity"] = json!({"type":"null"});
            unassessed["properties"]["confidence"] = json!({"type":"null"});
            unassessed["properties"]["unassessedReason"] = prose();
            json!({"type":"object","additionalProperties":false,"required":["version","summary","concepts"],"properties":{
                "version":{"type":"integer","enum":[1]},"summary":prose(),"concepts":{"type":"array","items":{"anyOf":[rated,unassessed]}}
            }})
        }
        NativeResponseShape::DiscoveryV1 => json!({
            "type":"object", "additionalProperties":false,
            "required":["version","outcome","candidate","repositoryFactHashes","knowledgePageIds","requestedFileIds","reason"],
            "properties":{
                "version":{"type":"integer","enum":[1]},
                "outcome":{"type":"string","enum":["inspect","no_candidate"]},
                "candidate":nullable(json!({
                    "type":"object", "additionalProperties":false,
                    "required":["targetSurface","title","hypothesis"],
                    "properties":{"targetSurface":target_surface(),"title":title(),"hypothesis":prose()}
                })),
                "repositoryFactHashes":references(),
                "knowledgePageIds":references(),
                "requestedFileIds":{"type":"array","items":{"type":"integer"}},
                "reason":nullable(prose())
            }
        }),
        NativeResponseShape::AssessmentV1 => json!({
            "type":"object", "additionalProperties":false,
            "required":["version","outcome","summary","repositoryFactHashes","knowledgePageIds","unverifiedChecks","proposal","noProposalReason"],
            "properties":{
                "version":{"type":"integer","enum":[1]},
                "outcome":{"type":"string","enum":["proposed","no_proposal"]},
                "summary":{"type":"string", "description":"A single-line declarative assessment of supplied evidence using nouns for execution concerns; avoid run, execute, invoke, make, just, pass and successful. Describe validation scope with nouns; detailed proposed validation conditions belong in unverifiedChecks. Never include commands, execution instructions or completed-check claims; avoid ambiguous make/just phrasing."},
                "repositoryFactHashes":references(),
                "knowledgePageIds":references(),
                "unverifiedChecks":{"type":"array", "items":{"type":"string", "description":"A proposed validation condition, at most 200 characters. Start with Whether and end with remains unverified. State the condition directly with nouns for execution concerns, avoiding run, execute, invoke, make, just, pass and successful; no instructions or infinitive execution verbs. Never claim checks were performed."}},
                "proposal":nullable(json!({
                    "type":"object", "additionalProperties":false,
                    "required":["targetSurface","title","summary"],
                    "properties":{"targetSurface":target_surface(),"title":title(),"summary":{"type":"string", "description":"Prospective declarative sentences using would describe the bounded target, proposed change, expected benefit, validation scope and rollback. Use nouns for execution concerns, avoiding run, execute, invoke, make, just, pass and successful. Name validation scope with descriptive nouns without completion predicates or execution verbs; detailed proposed validation conditions belong in unverifiedChecks. Never include commands, execution instructions, code or claims that checks were performed; avoid ambiguous make/just phrasing."}}
                })),
                "noProposalReason":nullable(prose())
            }
        }),
    }
}

pub(super) fn write(
    shape: NativeResponseShape,
    directory: &Path,
) -> Result<PathBuf, ProviderOperationError> {
    let bytes = serde_json::to_vec(&schema(shape))
        .map_err(|_| invalid("could not encode native response constraint"))?;
    if bytes.len() > 8192 {
        return Err(invalid(
            "native response constraint exceeds its fixed limit",
        ));
    }
    let path = directory.join("response-schema.json");
    fs::write(&path, bytes).map_err(|_| invalid("could not prepare native response constraint"))?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn improvement_constraints_cover_both_strict_protocol_phases() {
        let evidence = schema(NativeResponseShape::ImprovementEvidenceV1);
        assert_eq!(
            evidence["required"],
            json!(["version", "repositoryReads", "knowledgePageIds", "finish"])
        );
        assert_eq!(evidence["additionalProperties"], false);
        assert_eq!(
            evidence["properties"]["repositoryReads"]["items"]["additionalProperties"],
            false
        );
        let final_shape = schema(NativeResponseShape::ImprovementFinalV1);
        assert_eq!(final_shape["additionalProperties"], false);
        assert_eq!(
            final_shape["properties"]["opportunities"]["items"]["additionalProperties"],
            false
        );
        assert!(final_shape["required"]
            .as_array()
            .unwrap()
            .contains(&json!("concepts")));
        assert!(serde_json::to_vec(&final_shape).unwrap().len() <= 8192);
    }

    #[test]
    fn readiness_constraints_keep_unassessed_confidence_null() {
        let constraint = schema(NativeResponseShape::ReadinessV1);
        let alternatives = constraint["properties"]["concepts"]["items"]["anyOf"]
            .as_array()
            .expect("rated and unassessed are distinct row alternatives");
        assert_eq!(alternatives.len(), 2);
        assert_eq!(alternatives[0]["properties"]["maturity"]["type"], "integer");
        assert_eq!(
            alternatives[0]["properties"]["confidence"]["type"],
            "string"
        );
        assert_eq!(
            alternatives[0]["properties"]["unassessedReason"]["type"],
            "null"
        );
        assert_eq!(alternatives[1]["properties"]["maturity"]["type"], "null");
        assert_eq!(alternatives[1]["properties"]["confidence"]["type"], "null");
        assert_eq!(
            alternatives[1]["properties"]["unassessedReason"]["type"],
            "string"
        );
        assert!(serde_json::to_vec(&constraint).unwrap().len() <= 8192);
    }
}
