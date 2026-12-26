// Copy to Assets/Editor in your own avatar Unity project. No VRChat client access.
using System.Globalization;
using UnityEngine;
using UnityEditor;

public static class VRFusionAvatarExporter
{
    [MenuItem("Tools/VRFusion/Copy avatar FBT profile (T-pose)")]
    public static void Export()
    {
        var selected=Selection.activeGameObject;
        Animator animator=selected==null?null:selected.GetComponentInChildren<Animator>(true);
        if (!animator || !animator.avatar || !animator.avatar.isValid || !animator.avatar.isHuman) {
            EditorUtility.DisplayDialog("VRFusion","Select a valid humanoid avatar in an upright T-pose.","OK"); return;
        }
        HumanBodyBones[] bones = { HumanBodyBones.Hips, HumanBodyBones.Chest, HumanBodyBones.Head,
            HumanBodyBones.LeftUpperArm, HumanBodyBones.RightUpperArm, HumanBodyBones.LeftLowerArm, HumanBodyBones.RightLowerArm,
            HumanBodyBones.LeftUpperLeg, HumanBodyBones.RightUpperLeg, HumanBodyBones.LeftLowerLeg, HumanBodyBones.RightLowerLeg,
            HumanBodyBones.LeftFoot, HumanBodyBones.RightFoot, HumanBodyBones.LeftToes, HumanBodyBones.RightToes };
        Vector3[] b = new Vector3[15];
        bool leftToePresent=false,rightToePresent=false;
        for(int i=0;i<bones.Length;i++) {
            Transform t=animator.GetBoneTransform(bones[i]);
            if (t==null) {
                if (i<13) { EditorUtility.DisplayDialog("VRFusion","Missing humanoid bone: "+bones[i],"OK"); return; }
                continue;
            }
            b[i]=t.position;
            if(i==13) leftToePresent=true; if(i==14) rightToePresent=true;
        }
        string code=BuildCode(b,leftToePresent,rightToePresent);
        if(code.Length==0) { EditorUtility.DisplayDialog("VRFusion","Pose/geometry invalid. Set an upright T-pose with both legs straight and arms horizontal.","OK"); return; }
        EditorGUIUtility.systemCopyBuffer=code;
        Debug.Log(code);
        EditorUtility.DisplayDialog("VRFusion","Profile copied. Paste into VRFusion > Kinect & floor > FBT avatar profile.","OK");
    }
    private static string BuildCode(Vector3[] b,bool leftToePresent,bool rightToePresent) {
        Vector3 hip = b[0], chest = b[1], head = b[2];
        Vector3 leftShoulder = b[3], rightShoulder = b[4];
        Vector3 leftElbow = b[5], rightElbow = b[6];
        Vector3 leftHip = b[7], rightHip = b[8], leftKnee = b[9], rightKnee = b[10];
        Vector3 leftFoot = b[11], rightFoot = b[12], leftToe = b[13], rightToe = b[14];
        if (!leftToePresent) leftToe = leftFoot;
        if (!rightToePresent) rightToe = rightFoot;
        float ground = Mathf.Min(Mathf.Min(leftFoot.y, rightFoot.y), Mathf.Min(leftToe.y, rightToe.y));
        float height = head.y-ground;
        Vector3 lateral = rightShoulder-leftShoulder; lateral.y = 0f;
        float width = lateral.magnitude;
        if (!(height>0.15f && height<10f) || !(width/height>0.06f && width/height<0.7f)) return "";
        lateral /= width;
        if (Mathf.Abs(leftElbow.y-leftShoulder.y)>0.12f*height || Mathf.Abs(rightElbow.y-rightShoulder.y)>0.12f*height ||
            Vector3.Dot(leftElbow-leftShoulder,lateral)>-0.06f*height || Vector3.Dot(rightElbow-rightShoulder,lateral)<0.06f*height ||
            leftHip.y-leftKnee.y<0.08f*height || rightHip.y-rightKnee.y<0.08f*height ||
            leftKnee.y-leftFoot.y<0.08f*height || rightKnee.y-rightFoot.y<0.08f*height ||
            (leftHip.y-leftKnee.y)<0.75f*Vector3.Distance(leftHip,leftKnee) ||
            (rightHip.y-rightKnee.y)<0.75f*Vector3.Distance(rightHip,rightKnee) ||
            (leftKnee.y-leftFoot.y)<0.75f*Vector3.Distance(leftKnee,leftFoot) ||
            (rightKnee.y-rightFoot.y)<0.75f*Vector3.Distance(rightKnee,rightFoot)) return "";
        Vector3[] anchors = new Vector3[8];
        anchors[0] = hip;
        anchors[1] = Vector3.Lerp(chest, (leftShoulder+rightShoulder)*0.5f, 0.35f);
        anchors[2] = Vector3.Lerp(leftToe,leftFoot,0.5f); anchors[3] = Vector3.Lerp(rightToe,rightFoot,0.5f);
        anchors[4] = Vector3.Lerp(leftKnee,leftHip,0.25f); anchors[5] = Vector3.Lerp(rightKnee,rightHip,0.25f);
        anchors[6] = Vector3.Lerp(leftElbow,leftShoulder,0.5f); anchors[7] = Vector3.Lerp(rightElbow,rightShoulder,0.5f);
        string code = "VRFAV1:";
        for (int i=0;i<8;i++) {
            float x=Vector3.Dot(anchors[i]-hip,lateral)/height, y=(anchors[i].y-ground)/height;
            if (!(x>=-1f && x<=1f && y>=-0.1f && y<=1.2f)) return "";
            if (i>0) code += ",";
            code += Mathf.RoundToInt(x*1000f).ToString(CultureInfo.InvariantCulture)+","+Mathf.RoundToInt(y*1000f).ToString(CultureInfo.InvariantCulture);
        }
        return code;
    }
}
